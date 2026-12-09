#!/usr/bin/env python3
"""Install only the audited small runtime/ContentB modules, then prove private UIKit frames.

The original cache and other guests remain installed; an intentional host cold start
stops other guests. This is one App in private mappings, not multi-App acceptance.
"""
import argparse
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import time
import zipfile
ROOT=Path(__file__).resolve().parents[1]
HDC='/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony/toolchains/hdc'
BUNDLE='fun.oboard.harmonios'
MODULE='guest_contentmatrixb_2db154a6'
GUEST='org.harmonios.contentmatrix.b'

def managed_observation_ready(pid,frame,state):
    return bool(state) and bool(frame) and state.get('running') and state.get('appExecuted') and state.get('validFrameCount',0)>0 and frame.get('guestSessionId')==state.get('handle') and frame.get('presented',True) and not state.get('finished') and not state.get('stopRequested') and state.get('logicalPid')==state.get('handle') and state.get('logicalPid')!=int(pid or 0) and str(state.get('hostPid'))==pid

def verify(device,output,install=True,private=True,runtime_hsp=None,guest_hap=None,managed=False):
    output=output.resolve();output.mkdir(parents=True,exist_ok=True)
    def call(name,*args):
        try:
            result=subprocess.run([HDC,'-t',device,*map(str,args)],capture_output=True,text=True,timeout=240 if args and args[0]=='install' else 60)
        except subprocess.TimeoutExpired as error:
            def readable(value):return value.decode(errors='replace') if isinstance(value,bytes) else value or ''
            (output/(name+'.log')).write_text(readable(error.stdout)+readable(error.stderr)+'\nobserver timeout; inspect device state before retrying\n')
            raise
        text=result.stdout+result.stderr;(output/(name+'.log')).write_text(text);result.check_returncode()
        if any(line.startswith('[Fail]') for line in text.splitlines()):
            raise RuntimeError(f'HDC command failed; inspect {output/(name+".log")} before retrying')
        return text
    def inventory(name):
        text=call(name,'shell','bm','dump','-n',BUNDLE)
        if '{' not in text:raise RuntimeError(f'Bundle dump has no JSON; inspect {output/(name+".log")}')
        return json.loads(text[text.index('{'):])
    before=inventory('bundle-before')
    if before['versionCode']!=1000041:raise RuntimeError('host version changed; refusing diagnostic replacement')
    packages=[runtime_hsp or ROOT/'hmruntime/build/default/outputs/default/hmruntime-default-signed.hsp',guest_hap or ROOT/f'apps/{MODULE}/build/default/outputs/default/{MODULE}-default-signed.hap']
    manifest=[]
    for index,path in enumerate(packages):
        with zipfile.ZipFile(path) as z:
            info=json.loads(z.read('module.json'));name=info['module']['name']
            if info['app']['bundleName']!=BUNDLE or info['app']['versionCode']!=1000041 or name!=('hmruntime' if index==0 else MODULE):raise RuntimeError('package identity changed')
            if any('libhm_ioscache' in n for n in z.namelist()):raise RuntimeError('small package unexpectedly includes cache')
            libraries=[{'path':n,'sha256':hashlib.sha256(z.read(n)).hexdigest()} for n in z.namelist() if n.endswith('.so')]
        manifest.append({'path':str(path),'sha256':hashlib.sha256(path.read_bytes()).hexdigest(),'module':name,'libraries':libraries})
    (output/'packages.json').write_text(json.dumps(manifest,indent=2)+'\n')
    call('stop','shell','aa','force-stop',BUNDLE)
    if install:
        if shutil.disk_usage(ROOT).free<8*1024**3:raise RuntimeError('8 GiB disk reserve')
        if 'install bundle successfully' not in call('install-runtime','install',packages[0]):raise RuntimeError('runtime installation rejected')
        modules=before.get('hapModuleInfos',before.get('hapModulesInfo',[]))
        if any(m.get('name',m.get('moduleName'))==MODULE for m in modules):
            reply=call('uninstall-guest-module','shell','bm','uninstall','-n',BUNDLE,'-m',MODULE,'-k')
            if 'successfully' not in reply:raise RuntimeError('module replacement rejected')
        if 'install bundle successfully' not in call('install-guest','install',packages[1]):raise RuntimeError('guest installation rejected')
    after=inventory('bundle-after')
    def names(bundle):return {x.get('name',x.get('moduleName')) for x in bundle.get('hapModuleInfos',bundle.get('hapModulesInfo',[]))}
    if not names(before).issubset(names(after)):raise RuntimeError('an existing host module disappeared')
    call('clear-hilog','shell','hilog','-r');call('wake','shell','power-shell','wakeup')
    args=['shell','aa','start','-b',BUNDLE,'-m',MODULE,'-a','Guest_b231ce91Ability']
    if managed:args += ['--pb','managedGuest','true']
    elif private:args+=['--pb','privateGuest','true']
    else:args+=['--pb','managedGuest','false']
    if 'start ability successfully' not in call('launch',*args):raise RuntimeError('ability did not start')
    start=time.monotonic();lines={};pid=None;frame=None;reason=None;addresses=None;managed_state=None
    while time.monotonic()-start<90:
        processes=call('processes','shell','ps','-A','-o','PID,ARGS')
        pid=next((line.split()[0] for line in processes.splitlines() if line.split()[1:]==[BUNDLE]),pid)
        text=call('hilog-snapshot','shell','hilog','-x','-T','Harmonios,HarmoniosGuest,HarmoniosScene,HarmoniosSignal,HarmoniosCARenderer,RecoveryFrames,AppRunner,HarmoniosLoad,PrivateGuestState,ManagedGuestState')
        for line in text.splitlines():
            if not pid or len(line.split())<3 or line.split()[2]!=pid:continue
            lines[line]=None
            if 'ManagedGuestState:' in line:
                tail=line.split('ManagedGuestState:',1)[1];managed_state=json.loads(tail[tail.index('{'):])
            if 'Private guest preparation failed:' in line or (managed and 'runApp error:' in line):reason=line
            if 'Private guest prepared ' in line:
                match=re.search(r'cache=(0x[0-9a-f]+) originalCache=(0x[0-9a-f]+) bootstrap=(0x[0-9a-f]+) originalBootstrap=(0x[0-9a-f]+) target=(0x[0-9a-f]+) originalTarget=(0x[0-9a-f]+)',line)
                if match:addresses=dict(zip(['cache','originalCache','bootstrap','originalBootstrap','target','originalTarget'],match.groups()))
            if 'RecoveryFrames:' in line and f'guest={GUEST} frames=' in line:
                report=json.loads(line.split(' frames=',1)[1])
                frame=next((f for f in report.get('recentFrames',[]) if f.get('source')=='guest-layer-snapshot' and f.get('contentHash')=='0x194bab7ffe1a76a5' and f.get('width')==1272 and f.get('height')==2860),frame)
        (output/'hilog.txt').write_text('\n'.join(lines)+'\n')
        if reason or (frame and (not managed or managed_observation_ready(pid,frame,managed_state))):break
        time.sleep(2)
    log='\n'.join(lines)
    private_distinct=bool(addresses) and all(addresses[k]!=addresses['original'+k[0].upper()+k[1:]] for k in ['cache','bootstrap','target'])
    app_entered='AppCode first executed at pc=' in log
    managed_valid=managed_observation_ready(pid,frame,managed_state)
    passed=bool(frame) and ((managed_valid and private_distinct and app_entered and 'Guest memory mode=managed' in log) if managed else (not private or (private_distinct and app_entered and 'Guest memory mode=private' in log)))
    result={'device':device,'passed':passed,'pid':pid,'privateRequested':private,'managedRequested':managed,'managedState':managed_state,'privateAddressesDistinct':private_distinct,'appCodeExecuted':app_entered,'addresses':addresses,'frame':frame,'observedSeconds':time.monotonic()-start,'failure':reason,'scope':('one real UIKit App through managed registry; not two-App acceptance' if managed else 'one real UIKit App in private mappings; not two-App acceptance' if private else 'default UIKit startup control; not two-App acceptance')}
    (output/'result.json').write_text(json.dumps(result,indent=2)+'\n')
    remote='/data/local/tmp/private-guest-frame.jpeg';call('screenshot','shell','snapshot_display','-f',remote);call('screenshot-recv','file','recv',remote,output/'screen.jpeg')
    print(json.dumps(result),flush=True)
    if not passed:raise RuntimeError('private/full-frame criteria were not met; inspect raw evidence')

if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__);parser.add_argument('--device',required=True);parser.add_argument('--output',type=Path,required=True);parser.add_argument('--runtime-hsp',type=Path);parser.add_argument('--guest-hap',type=Path);parser.add_argument('--no-install',action='store_true');parser.add_argument('--legacy',action='store_true');parser.add_argument('--managed',action='store_true');args=parser.parse_args()
    if args.managed and args.legacy:parser.error('--managed and --legacy are mutually exclusive')
    verify(args.device,args.output,not args.no_install,not args.legacy and not args.managed,args.runtime_hsp,args.guest_hap,args.managed)
