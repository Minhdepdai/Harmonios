#import <UIKit/UIKit.h>
#include <arpa/inet.h>
#include <errno.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdio.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <unistd.h>
#ifndef BUTTON_GLASS_PATTERN
#define BUTTON_GLASS_PATTERN 0
#endif
#ifndef BUTTON_APPEARANCE
#define BUTTON_APPEARANCE 0
#endif
#ifndef GUEST_TAG
#define GUEST_TAG "A"
#endif
#ifndef HTTP_HOST
#define HTTP_HOST "10.0.0.2"
#endif
#ifndef HTTP_PORT
#define HTTP_PORT 51098
#endif
static atomic_uint_fast64_t ticks, clicks, successes, attempts;
static atomic_int networkError;
static void Report(const char *event) {
    char line[512];
    int n=snprintf(line,sizeof(line),"[HarmoniosProbe] DUAL_GUEST_JSON {\"guest\":\"%s\",\"event\":\"%s\",\"pid\":%d,\"ticks\":%llu,\"clicks\":%llu,\"network\":%llu,\"attempts\":%llu,\"error\":%d}\n",GUEST_TAG,event,getpid(),(unsigned long long)atomic_load(&ticks),(unsigned long long)atomic_load(&clicks),(unsigned long long)atomic_load(&successes),(unsigned long long)atomic_load(&attempts),atomic_load(&networkError));
    if(n>0&&(size_t)n<sizeof(line))write(STDERR_FILENO,line,(size_t)n);
}
static void *Network(void *unused) {
    (void)unused;
    int previousError=-1;
    for(;;) {
        uint64_t sequence=atomic_fetch_add(&attempts,1)+1;
        int error=0,fd=socket(AF_INET,SOCK_STREAM,0);
        if(fd<0)error=errno;
        else {
            struct timeval limit={2,0};
            setsockopt(fd,SOL_SOCKET,SO_RCVTIMEO,&limit,sizeof(limit));
            setsockopt(fd,SOL_SOCKET,SO_SNDTIMEO,&limit,sizeof(limit));
            struct sockaddr_in address={0};address.sin_len=sizeof(address);address.sin_family=AF_INET;address.sin_port=htons(HTTP_PORT);
            if(inet_pton(AF_INET,HTTP_HOST,&address.sin_addr)!=1)error=EINVAL;
            else if(connect(fd,(struct sockaddr *)&address,sizeof(address)))error=errno;
            else {
                char request[512];int length=snprintf(request,sizeof(request),"GET /guest/%s?seq=%llu&ticks=%llu&clicks=%llu HTTP/1.0\r\nHost: " HTTP_HOST "\r\nConnection: close\r\n\r\n",GUEST_TAG,(unsigned long long)sequence,(unsigned long long)atomic_load(&ticks),(unsigned long long)atomic_load(&clicks));
                size_t sent=0;
                while(sent<(size_t)length) {ssize_t n=send(fd,request+sent,(size_t)length-sent,0);if(n<=0){error=errno?errno:EIO;break;}sent+=(size_t)n;}
                char reply[2048]={0};size_t used=0;
                while(!error&&used+1<sizeof(reply)) {ssize_t n=recv(fd,reply+used,sizeof(reply)-used-1,0);if(n<0){error=errno;break;}if(!n)break;used+=(size_t)n;}
                char expected[80];snprintf(expected,sizeof(expected),"OK %s %llu\n",GUEST_TAG,(unsigned long long)sequence);
                if(!error&&strstr(reply," 200 ")&&strstr(reply,expected))atomic_fetch_add(&successes,1);
                else if(!error)error=EPROTO;
            }
            close(fd);
        }
        atomic_store(&networkError,error);if(sequence<=3||error!=previousError||sequence%20==0)Report("network");previousError=error;usleep(750000);
    }
    return NULL;
}
@interface CounterViewController : UIViewController
@property(nonatomic,strong) UILabel *status;
@property(nonatomic,strong) NSTimer *clock;
@end
@implementation CounterViewController
- (void)viewDidLoad {
    [super viewDidLoad];
    self.view.backgroundColor=strcmp(GUEST_TAG,"A")==0?[UIColor colorWithRed:0.10 green:0.18 blue:0.34 alpha:1]:[UIColor colorWithRed:0.12 green:0.30 blue:0.19 alpha:1];
    UILabel *title=[[UILabel alloc]initWithFrame:CGRectMake(20,80,300,45)];title.text=@"Guest " GUEST_TAG;title.textColor=UIColor.whiteColor;title.font=[UIFont boldSystemFontOfSize:28];[self.view addSubview:title];
    self.status=[[UILabel alloc]initWithFrame:CGRectMake(20,140,300,130)];self.status.numberOfLines=4;self.status.textColor=UIColor.whiteColor;self.status.font=[UIFont systemFontOfSize:20];[self.view addSubview:self.status];
#if BUTTON_GLASS_PATTERN
    // Diagnostic stripes extend beyond the button so blur can be measured
    // against the same unoccluded background. Disabled for ordinary fixtures.
    for (NSInteger i=0;i<20;++i) {
        UIView *stripe=[[UIView alloc]initWithFrame:CGRectMake(20+i*14,280,14,104)];
        stripe.backgroundColor=i%2?UIColor.whiteColor:UIColor.blackColor;
        [self.view addSubview:stripe];
    }
#endif
    UIButton *button=[UIButton buttonWithType:UIButtonTypeSystem];
#if BUTTON_APPEARANCE == 0
    button.backgroundColor=UIColor.whiteColor;[button setTitle:@"Add one click" forState:UIControlStateNormal];
#else
    UIButtonConfiguration *configuration = BUTTON_APPEARANCE == 2 ? UIButtonConfiguration.glassButtonConfiguration : UIButtonConfiguration.filledButtonConfiguration;
    configuration.title=@"Add one click";
    configuration.cornerStyle=UIButtonConfigurationCornerStyleLarge;
    if (BUTTON_APPEARANCE == 1) {
        configuration.baseBackgroundColor=UIColor.whiteColor;
        configuration.baseForegroundColor=UIColor.systemBlueColor;
    }
    button.configuration=configuration;
#endif
    button.frame=CGRectMake(20,300,280,64);
    [button addTarget:self action:@selector(clicked:) forControlEvents:UIControlEventTouchUpInside];[self.view addSubview:button];
    self.clock=[NSTimer timerWithTimeInterval:1 target:self selector:@selector(tick:) userInfo:nil repeats:YES];[[NSRunLoop mainRunLoop]addTimer:self.clock forMode:NSRunLoopCommonModes];
    pthread_t thread;int error=pthread_create(&thread,NULL,Network,NULL);if(!error)pthread_detach(thread);else atomic_store(&networkError,error);
    [self updateLabel];Report("view-ready");
}
- (void)updateLabel {self.status.text=[NSString stringWithFormat:@"Timer: %llu\nHTTP: %llu / %llu\nClicks: %llu",(unsigned long long)atomic_load(&ticks),(unsigned long long)atomic_load(&successes),(unsigned long long)atomic_load(&attempts),(unsigned long long)atomic_load(&clicks)];}
- (void)tick:(NSTimer *)timer {(void)timer;atomic_fetch_add(&ticks,1);[self updateLabel];if(atomic_load(&ticks)%3==0)Report("timer");}
- (void)clicked:(UIButton *)button {(void)button;atomic_fetch_add(&clicks,1);[self updateLabel];Report("click");}
@end
@interface CounterSceneDelegate : UIResponder <UIWindowSceneDelegate>
@property(nonatomic,strong) UIWindow *window;
@end
@implementation CounterSceneDelegate
- (void)scene:(UIScene *)scene willConnectToSession:(UISceneSession *)session options:(UISceneConnectionOptions *)options {
    (void)session;(void)options;
    if(![scene isKindOfClass:UIWindowScene.class])return;
    self.window=[[UIWindow alloc]initWithWindowScene:(UIWindowScene *)scene];self.window.rootViewController=[CounterViewController new];[self.window makeKeyAndVisible];Report("scene-ready");
}
- (void)sceneDidEnterBackground:(UIScene *)scene {(void)scene;Report("background");}
- (void)sceneDidBecomeActive:(UIScene *)scene {(void)scene;Report("active");}
@end
@interface CounterAppDelegate : UIResponder <UIApplicationDelegate>
@end
@implementation CounterAppDelegate
- (BOOL)application:(UIApplication *)application didFinishLaunchingWithOptions:(NSDictionary *)options {(void)application;(void)options;Report("launch");return YES;}
- (UISceneConfiguration *)application:(UIApplication *)application configurationForConnectingSceneSession:(UISceneSession *)session options:(UISceneConnectionOptions *)options {
    (void)application;(void)options;UISceneConfiguration *config=[[UISceneConfiguration alloc]initWithName:@"Default" sessionRole:session.role];config.delegateClass=CounterSceneDelegate.class;return config;
}
@end
int main(int argc,char **argv) {@autoreleasepool {return UIApplicationMain(argc,argv,nil,NSStringFromClass(CounterAppDelegate.class));}}
