#!/usr/bin/env python3
"""Prove two real UIKit guests and foreground switches in one existing host.

This is a graphics/session gate. Guest timer/network/input updates and resource
teardown remain separate requirements, even if this gate passes.
"""
import argparse,hashlib,json,re,shutil,subprocess,time,zipfile
from pathlib import Path
ROOT=Path(__file__).resolve().parents[1]
HDC='/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony/toolchains/hdc'
HOST='fun.oboard.harmonios'
A=('guest_contentmatrixa_44eb1db5','Guest_b8adf0c7Ability','org.harmonios.contentmatrix.a')
B=('guest_contentmatrixb_2db154a6','Guest_b231ce91Ability','org.harmonios.contentmatrix.b')
def verify(device,output):
    output.mkdir(parents=True,exist_ok=True)
    if shutil.disk_usage(ROOT).free<8*1024**3:raise RuntimeError('8 GiB reserve')
    def call(name,*args):
        result=subprocess.run([HDC,'-t',device,*map(str,args)],capture_output=True,text=True,timeout=240 if args[0]=='install' else 60)
        (output/(name+'.log')).write_text(result.stdout+result.stderr);result.check_returncode();return result.stdout+result.stderr
    def inventory(name):
        value=call(name,'shell','bm','dump','-n',HOST);return json.loads(value[value.index('{'):])
    before=inventory('bundle-before')
    if before['versionCode']!=1000041:raise RuntimeError('fixed host version mismatch')
    def modules(value):return {m.get('name',m.get('moduleName')) for m in value.get('hapModuleInfos',value.get('hapModulesInfo',[]))}
    packages={}
    for label,module in [('a',A[0]),('b',B[0]),('runtime','hmruntime')]:
        suffix='hsp' if label=='runtime' else 'hap'
        path=ROOT/(f'hmruntime/build/default/outputs/default/hmruntime-default-signed.hsp' if label=='runtime' else f'apps/{module}/build/default/outputs/default/{module}-default-signed.hap')
        with zipfile.ZipFile(path) as archive:
            info=json.loads(archive.read('module.json'))
            if info['app']['bundleName']!=HOST or info['app']['versionCode']!=1000041 or info['module']['name']!=module:raise RuntimeError('package identity changed')
            if any(n.endswith('/libharmonios.so') for n in archive.namelist()) and label!='runtime':raise RuntimeError('guest embeds shared runtime')
            packages[label]={'path':str(path),'sha256':hashlib.sha256(path.read_bytes()).hexdigest(),'libraries':[{'path':n,'sha256':hashlib.sha256(archive.read(n)).hexdigest()} for n in archive.namelist() if n.endswith('.so')]}
    (output/'packages.json').write_text(json.dumps(packages,indent=2)+'\n')
    # A new feature is installed before starting either guest. The shared
    # runtime and ContentB must already be the audited owned-surface build.
    call('intentional-stop','shell','aa','force-stop',HOST)
    if A[0] in modules(before):
        if 'successfully' not in call('replace-a','shell','bm','uninstall','-n',HOST,'-m',A[0],'-k'):raise RuntimeError('module uninstall rejected')
    if 'install bundle successfully' not in call('install-a','install',packages['a']['path']):raise RuntimeError('A installation rejected')
    after=inventory('bundle-after')
    if not modules(before).issubset(modules(after)):raise RuntimeError('an existing module disappeared')
    call('clear-hilog','shell','hilog','-r');call('wake','shell','power-shell','wakeup')
    pid=None;states={};frames={};seen={};phases=[]
    def snapshot(label):
        nonlocal pid
        process=call(label+'-process','shell','ps','-A','-o','PID,ARGS')
        current=next((line.split()[0] for line in process.splitlines() if line.split()[1:]==[HOST]),None)
        if not current:raise RuntimeError('host exited')
        if pid and current!=pid:raise RuntimeError('host restarted during multi-App operation')
        pid=current
        text=call(label+'-hilog','shell','hilog','-x','-T','ManagedGuestState,RecoveryFrames,AppRunner,Harmonios,HarmoniosScene,HarmoniosLoad,HarmoniosSpecified')
        for line in text.splitlines():
            fields=line.split()
            if len(fields)<3 or fields[2]!=pid:continue
            seen[line]=None
            if 'ManagedGuestState:' in line:
                tail=line.split('ManagedGuestState:',1)[1];value=json.loads(tail[tail.index('{'):]);states[value['handle']]=value
            if 'RecoveryFrames:' in line:
                match=re.search(r'guest=([^ ]+) frames=(.*)',line)
                if match:frames[match[1]]=json.loads(match[2])
        (output/'hilog.txt').write_text('\n'.join(seen)+'\n')
        return {str(k):v.copy() for k,v in states.items()}
    def launch(label,app):
        if 'start ability successfully' not in call(label+'-launch','shell','aa','start','-b',HOST,'-m',app[0],'-a',app[1]):raise RuntimeError('ability launch rejected')
    def wait_frame(label,app):
        start=time.monotonic()
        while time.monotonic()-start<100:
            snapshot(label)
            for frame in frames.get(app[2],{}).get('recentFrames',[]):
                state=states.get(frame.get('guestSessionId'))
                if frame.get('source')=='guest-layer-snapshot' and frame.get('presented') is True and frame.get('width')==1272 and frame.get('height')==2860 and frame.get('nonBlackPixels',0)>0 and state and state.get('validFrameCount',0)>0 and state.get('running') and state.get('appExecuted') and not state.get('finished') and state.get('surfaceVisible'):
                    if app==B and frame['contentHash']!='0x194bab7ffe1a76a5':continue
                    return frame
            if 'runApp error:' in '\n'.join(seen):raise RuntimeError('guest UI reported startup error')
            time.sleep(2)
        raise RuntimeError('guest frame observation expired; current host remains available for diagnosis')
    def screen(label):
        remote=f'/data/local/tmp/harmonios-two-{label}.jpeg';call(label+'-screenshot','shell','snapshot_display','-f',remote);call(label+'-screenshot-recv','file','recv',remote,output/(label+'.jpeg'))
    launch('b-first',B);bframe=wait_frame('b-first',B);bid=bframe['guestSessionId'];screen('b-first')
    call('memory-b-only','shell','hidumper','--mem',pid)
    phases.append({'phase':'b-first','states':snapshot('b-first-complete')})
    launch('a-second',A);aframe=wait_frame('a-second',A);aid=aframe['guestSessionId'];screen('a-second')
    phases.append({'phase':'a-second','states':snapshot('a-second-complete')})
    if aid==bid or aframe['contentHash']==bframe['contentHash']:raise RuntimeError('guest identity/content did not diverge')
    for key in ['cache','bootstrap','target','rootTid','window']:
        if states[aid][key]==states[bid][key]:raise RuntimeError(f'shared guest-owned {key}')
    def wait_visibility(label,front,back):
        start=time.monotonic()
        while time.monotonic()-start<20:
            snapshot(label)
            if states[front].get('surfaceVisible') and not states[back].get('surfaceVisible') and all(states[i].get('running') and not states[i].get('finished') and not states[i].get('stopRequested') for i in [aid,bid]):return
            time.sleep(2)
        raise RuntimeError('visibility or continued execution was not observed')
    wait_visibility('a-foreground',aid,bid)
    launch('return-b',B);wait_visibility('return-b',bid,aid);screen('return-b');phases.append({'phase':'return-b','states':snapshot('return-b-complete')})
    launch('return-a',A);wait_visibility('return-a',aid,bid);screen('return-a');phases.append({'phase':'return-a','states':snapshot('return-a-complete')})
    # UI periodic logs can be absent while an Ability's page is hidden.
    # Measure the actual original root threads, not freshness of UI telemetry.
    def root_cpu(label):
        readings={}
        for handle in [aid,bid]:
            tid=states[handle]['rootTid']
            text=call(f'{label}-{handle}-stat','shell','cat',f'/proc/{pid}/task/{tid}/stat')
            fields=text[text.rfind(')')+1:].split()
            if len(fields)<20 or fields[0]=='Z':raise RuntimeError('original root thread is absent')
            readings[str(handle)]={'tid':tid,'startTicks':int(fields[19]),'cpuTicks':int(fields[11])+int(fields[12])}
        return readings
    cpu_before=root_cpu('continued-before');time.sleep(5);cpu_after=root_cpu('continued-after');snapshot('continued')
    if not all(cpu_after[str(i)]['startTicks']==cpu_before[str(i)]['startTicks'] and cpu_after[str(i)]['cpuTicks']>cpu_before[str(i)]['cpuTicks'] for i in [aid,bid]):raise RuntimeError('original guest root execution did not continue')
    call('memory','shell','hidumper','--mem',pid);call('smaps','shell','hidumper','--mem-smaps',pid,'-v')
    result={'passed':True,'hostPid':int(pid),'aHandle':aid,'bHandle':bid,'aFrame':aframe,'bFrame':bframe,'states':{str(k):v for k,v in states.items()},'phases':phases,'normalLaunchWithoutFlags':True,'rootCpuBefore':cpu_before,'rootCpuAfter':cpu_after,'fullGoalAcceptance':False,'scope':'two real UIKit guest roots, distinct frames and foreground surface switches only; guest timer/network/input updates and teardown not covered'}
    (output/'result.json').write_text(json.dumps(result,indent=2)+'\n');print(json.dumps(result),flush=True)
if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__);parser.add_argument('--device',required=True);parser.add_argument('--output',required=True,type=Path);args=parser.parse_args();verify(args.device,args.output)
