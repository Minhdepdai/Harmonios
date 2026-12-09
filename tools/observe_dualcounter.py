#!/usr/bin/env python3
"""Install the two small UIKit acceptance modules, observe one original guest.

Saves observations rather than collapsing frame, timer, network and input into
one PASS. A timeout leaves the current host available for diagnosis.
"""
import argparse,hashlib,json,re,shutil,subprocess,time,zipfile
from pathlib import Path
from verify_packaged_guest import inspect_guest_package
ROOT=Path(__file__).resolve().parents[1]
HDC='/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony/toolchains/hdc'
HOST='fun.oboard.harmonios'
APPS={'A':('guest_dualcountera_1c93fad6','Guest_90b50c6cAbility'),'B':('guest_dualcounterb_42a2bb6f','Guest_33410d70Ability')}
def run(device,output,seconds,install,start_second=False,background_seconds=30,stop_after=False):
    if shutil.disk_usage(ROOT).free<8*1024**3:raise RuntimeError("8 GiB reserve")
    output.mkdir(parents=True,exist_ok=True)
    def call(name,*args):
        result=subprocess.run([HDC,'-t',device,*map(str,args)],capture_output=True,text=True,timeout=240 if args[0]=='install' else 45)
        text=result.stdout+result.stderr;(output/(name+'.log')).write_text(text);result.check_returncode()
        if any(line.startswith('[Fail]') for line in text.splitlines()):
            raise RuntimeError(f'HDC command failed; inspect {output/(name+".log")} before retrying')
        return text
    def inventory(name):
        text=call(name,'shell','bm','dump','-n',HOST)
        if '{' not in text:raise RuntimeError(f'Bundle dump has no JSON; inspect {output/(name+".log")}')
        return json.loads(text[text.index('{'):])
    before=inventory('bundle-before')
    if before['versionCode']!=1000041:raise RuntimeError('fixed host version changed')
    def modules(data):return {m.get('name',m.get('moduleName')) for m in data.get('hapModuleInfos',data.get('hapModulesInfo',[]))}
    packages={}
    for tag,(module,_) in APPS.items():
        hap=ROOT/f'apps/{module}/build/default/outputs/default/{module}-default-signed.hap'
        with zipfile.ZipFile(hap) as z:
            info=json.loads(z.read('module.json'))
            if info['app']['bundleName']!=HOST or info['app']['versionCode']!=1000041 or info['module']['name']!=module:raise RuntimeError('package identity mismatch')
            if any(n.endswith('/libharmonios.so') or 'libhm_ioscache' in n for n in z.namelist()):raise RuntimeError('feature embeds shared library')
        packages[tag]={'path':str(hap),'sha256':hashlib.sha256(hap.read_bytes()).hexdigest(),**inspect_guest_package(hap,module)}
    (output/'packages.json').write_text(json.dumps(packages,indent=2)+'\n')
    if install:
        call('intentional-stop','shell','aa','force-stop',HOST)
        for tag,(module,_) in APPS.items():
            if module in modules(before):call('uninstall-'+tag,'shell','bm','uninstall','-n',HOST,'-m',module,'-k')
            if 'install bundle successfully' not in call('install-'+tag,'install',packages[tag]['path']):raise RuntimeError('install rejected')
        after=inventory('bundle-after')
        if not modules(before).issubset(modules(after)):raise RuntimeError('old module disappeared')
        call('clear-hilog','shell','hilog','-r');call('wake','shell','power-shell','wakeup')
        if 'start ability successfully' not in call('launch-A','shell','aa','start','-b',HOST,'-m',APPS['A'][0],'-a',APPS['A'][1]):raise RuntimeError('launch rejected')
    start=time.monotonic();pid=None;seen={};states={};guest=[];frames={};native_frames={};phases=[];second_ready_at=None
    while time.monotonic()-start<seconds:
        process=call('processes','shell','ps','-A','-o','PID,ARGS');current=next((line.split()[0] for line in process.splitlines() if line.split()[1:]==[HOST]),None)
        if not current:
            # aa start returns before the process is necessarily visible.
            # Only the initial, never-observed PID gets a bounded startup wait.
            if pid is None and time.monotonic()-start<15:
                time.sleep(0.25);continue
            raise RuntimeError('host not present; inspect saved state before restart')
        if pid and current!=pid:raise RuntimeError('host restarted during observation')
        pid=current
        text=call('hilog-snapshot','shell','hilog','-x','-T','ManagedGuestState,RecoveryFrames,AppRunner,Harmonios,HarmoniosScene,HarmoniosGuest,HarmoniosProbe,HarmoniosSignal,HarmoniosCARenderer,HarmoniosTouch')
        for line in text.splitlines():
            fields=line.split()
            if len(fields)<3 or fields[2]!=pid:continue
            fresh=line not in seen;seen[line]=None
            if 'ManagedGuestState:' in line:
                tail=line.split('ManagedGuestState:',1)[1];state=json.loads(tail[tail.index('{'):]);states[state['handle']]=state
            if 'DUAL_GUEST_JSON {' in line and fresh:
                value=line.split('DUAL_GUEST_JSON ',1)[1];decoder=json.JSONDecoder()
                try:entry,_=decoder.raw_decode(value);guest.append(entry)
                except json.JSONDecodeError:pass # Raw console fragments stay in hilog.
            if 'RecoveryFrames:' in line:
                match=re.search(r'guest=([^ ]+) frames=(.*)',line)
                if match:frames[match[1]]=json.loads(match[2])
            match=re.search(r'Continuous frame guest=(\d+).* frames=(.*)',line)
            if match:native_frames[int(match[1])]=json.loads(match[2])
        # The guest's own report supplies logical PID -> A/B identity. New
        # continuous records stay usable after first-frame logs leave hilog.
        identities={e['pid']:e['guest'] for e in guest if e.get('guest') in APPS and 'pid' in e}
        for handle,state in states.items():
            tag=identities.get(int(handle))
            if tag and 'sourceImageUuid' in state and state['sourceImageUuid']!=packages[tag]['sourceImageUuid']:
                raise RuntimeError('loaded native guest UUID differs from the package input; preserve the host and inspect deployment')
        for handle,report in native_frames.items():
            if handle in identities:frames['org.harmonios.dualcounter.'+identities[handle].lower()]=report
        def network(tag):
            return max((e.get('network',0) for e in guest if e.get('guest')==tag),default=0)
        def ready(tag):
            return network(tag)>0 and any(f.get('presented') and f.get('source')=='guest-layer-snapshot' for f in frames.get('org.harmonios.dualcounter.'+tag.lower(),{}).get('recentFrames',[]))
        # Preserve the exact same host and roots while changing the foreground.
        # These observations do not replace timer, input or lifecycle acceptance.
        if start_second and not phases and ready('A'):
            # Same host and actual Counter inputs: preserve the one-App point
            # before B is launched, rather than compare different experiments.
            call('memory-A-only','shell','hidumper','--mem',str(pid))
            phase={'action':'start-B','timeNs':time.time_ns(),'hostPid':int(pid),'networkA':network('A'),'states':dict(states)}
            if 'start ability successfully' not in call('launch-B','shell','aa','start','-b',HOST,'-m',APPS['B'][0],'-a',APPS['B'][1]):raise RuntimeError('B launch rejected')
            phases.append(phase)
        elif start_second and len(phases)==1 and ready('B'):
            if second_ready_at is None:
                second_ready_at=time.monotonic()
                phases[0].update({'secondGuestReadyTimeNs':time.time_ns(),'networkAWhenBReady':network('A'),'networkBWhenBReady':network('B')})
            if time.monotonic()-second_ready_at>=background_seconds and len(states)==2 and all(s.get('running') and not s.get('finished') for s in states.values()):
                call('memory-two-counter','shell','hidumper','--mem',str(pid))
                phase={'action':'return-A','timeNs':time.time_ns(),'hostPid':int(pid),'networkA':network('A'),'networkB':network('B'),'backgroundSecondsAfterBReady':time.monotonic()-second_ready_at,'states':dict(states)}
                if 'start ability successfully' not in call('return-A','shell','aa','start','-b',HOST,'-m',APPS['A'][0],'-a',APPS['A'][1]):raise RuntimeError('A return rejected')
                phases.append(phase)
        finished=any(state.get('finished') for state in states.values())
        result={'hostPid':int(pid),'observedSeconds':time.monotonic()-start,'states':states,'guestEvents':guest,'frames':frames,'foregroundActions':phases,'guestFinishedDuringObservation':finished,'observationEndReason':'guest-finished' if finished else 'observing','fullGoalAcceptance':False}
        (output/'hilog.txt').write_text('\n'.join(seen)+'\n');(output/'observation.json').write_text(json.dumps(result,indent=2)+'\n')
        if finished:break
        time.sleep(2)
    if not result['guestFinishedDuringObservation']:
        result['observationEndReason']='duration-elapsed'
    (output/'observation.json').write_text(json.dumps(result,indent=2)+'\n')
    remote='/data/local/tmp/dualcounter-observation.jpeg';call('screenshot','shell','snapshot_display','-f',remote);call('screenshot-recv','file','recv',remote,output/'screen.jpeg')
    if stop_after:
        call('planned-diagnostic-cleanup','shell','aa','force-stop',HOST)
        result['intentionallyStoppedAfterBoundedDiagnostic']=True
        (output/'observation.json').write_text(json.dumps(result,indent=2)+'\n')
    print(json.dumps(result),flush=True)
    if result['guestFinishedDuringObservation']:
        raise RuntimeError(f'guest finished during observation; inspect {output/"observation.json"}; no restart was attempted')
if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__);parser.add_argument('--device',required=True);parser.add_argument('--output',type=Path,required=True);parser.add_argument('--seconds',type=int,default=90);parser.add_argument('--observe-existing',action='store_true');parser.add_argument('--start-second',action='store_true',help='after A renders and receives HTTP, start B; after B does likewise, return A in the same host');parser.add_argument('--stop-after-observation',action='store_true',help='explicit planned cleanup after a bounded diagnostic; default leaves original host running');args=parser.parse_args();run(args.device,args.output,args.seconds,not args.observe_existing,args.start_second,stop_after=args.stop_after_observation)
