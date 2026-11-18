#!/usr/bin/env python3
"""Build two fixed, small UIKit guest IPAs. No simulator or shared cache build."""
from pathlib import Path
import argparse,hashlib,json,plistlib,shutil,subprocess,zipfile
HERE=Path(__file__).resolve().parent
parser=argparse.ArgumentParser();parser.add_argument('--glass-pattern',action='store_true');parser.add_argument('--button-style',choices=['legacy','filled','glass'],default='filled');parser.add_argument('--host',default='10.0.0.2');parser.add_argument('--port',type=int,default=51098);parser.add_argument('--output',type=Path,default=HERE/'artifact');args=parser.parse_args()
if shutil.disk_usage(HERE).free<9*1024**3:raise SystemExit('9 GiB free required, including 8 GiB reserve')
output=args.output.resolve()
if output.exists():raise SystemExit('refusing to overwrite existing fixed fixtures')
sdk=subprocess.check_output(['xcrun','--sdk','iphoneos','--show-sdk-path'],text=True).strip();output.mkdir()
shutil.copyfile(HERE/'Guest.m',output/'Guest.m');shutil.copyfile(Path(__file__),output/'build.py')
manifest={'sourceSnapshot':'Guest.m','builderSnapshot':'build.py','glassPattern':args.glass_pattern,'buttonStyle':args.button_style,'sdk':sdk,'host':args.host,'port':args.port,'sourceSha256':hashlib.sha256((output/'Guest.m').read_bytes()).hexdigest(),'apps':[]}
for tag in ['A','B']:
    name='DualCounter'+tag;app=output/(name+'.app');app.mkdir()
    command=['xcrun','--sdk','iphoneos','clang','-target','arm64-apple-ios27.0','-isysroot',sdk,'-fobjc-arc','-O0','-Wall','-Wextra','-Werror','-DBUTTON_GLASS_PATTERN='+str(int(args.glass_pattern)),'-DBUTTON_APPEARANCE='+str({'legacy':0,'filled':1,'glass':2}[args.button_style]),'-DGUEST_TAG="'+tag+'"','-DHTTP_HOST="'+args.host+'"','-DHTTP_PORT='+str(args.port),str(output/'Guest.m'),'-framework','UIKit','-framework','Foundation','-o',str(app/name)]
    result=subprocess.run(command,capture_output=True,text=True);(output/(name+'-build.log')).write_text(result.stdout+result.stderr);result.check_returncode()
    info={'CFBundleExecutable':name,'CFBundleIdentifier':'org.harmonios.dualcounter.'+tag.lower(),'CFBundleName':name,'CFBundleDisplayName':name,'CFBundlePackageType':'APPL','CFBundleShortVersionString':'1.0','CFBundleVersion':'1','MinimumOSVersion':'27.0','DTSDKName':'iphoneos27.0','LSRequiresIPhoneOS':True,'UIDeviceFamily':[1],'UILaunchScreen':{},'UIApplicationSceneManifest':{'UIApplicationSupportsMultipleScenes':False,'UISceneConfigurations':{'UIWindowSceneSessionRoleApplication':[{'UISceneConfigurationName':'Default','UISceneDelegateClassName':'CounterSceneDelegate'}]}}}
    (app/'Info.plist').write_bytes(plistlib.dumps(info))
    entitlements=output/(name+'-entitlements.plist')
    entitlements.write_bytes(plistlib.dumps({'application-identifier':'HMTEST0001.'+info['CFBundleIdentifier'],'com.apple.developer.team-identifier':'HMTEST0001','get-task-allow':True}))
    subprocess.run(['codesign','--force','--sign','-','--timestamp=none','--entitlements',str(entitlements),'--generate-entitlement-der',str(app)],check=True,capture_output=True)
    subprocess.run(['codesign','--verify','--strict',str(app)],check=True,capture_output=True)
    ipa=output/(name+'.ipa')
    with zipfile.ZipFile(ipa,'w',zipfile.ZIP_DEFLATED) as z:
        for path in sorted(app.rglob('*')):
            if path.is_file():z.write(path,'Payload/'+app.name+'/'+str(path.relative_to(app)))
    manifest['apps'].append({'tag':tag,'ipa':str(ipa),'ipaSha256':hashlib.sha256(ipa.read_bytes()).hexdigest(),'executableSha256':hashlib.sha256((app/name).read_bytes()).hexdigest(),'compilerCommand':command,'adHocSigned':True})
(output/'manifest.json').write_text(json.dumps(manifest,indent=2)+'\n');print(json.dumps(manifest))
