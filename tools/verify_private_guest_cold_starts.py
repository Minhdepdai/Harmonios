#!/usr/bin/env python3
"""Repeat private UIKit cold starts against unchanged signed packages.

Install once with verify_private_guest_frame.py, then supply that first evidence
with --first-evidence. This accepts one App's frame baseline, not two-App behavior.
"""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys
ROOT=Path(__file__).resolve().parents[1]

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--device',required=True);parser.add_argument('--output',type=Path,required=True)
    parser.add_argument('--first-evidence',type=Path);parser.add_argument('--count',type=int,default=10)
    parser.add_argument('--runtime-hsp',type=Path,default=ROOT/'hmruntime/build/default/outputs/default/hmruntime-default-signed.hsp')
    parser.add_argument('--guest-hap',type=Path,default=ROOT/'apps/guest_contentmatrixb_2db154a6/build/default/outputs/default/guest_contentmatrixb_2db154a6-default-signed.hap')
    args=parser.parse_args()
    if not 1<=args.count<=100:parser.error('--count must be between 1 and 100')
    out=args.output.resolve();out.mkdir(parents=True,exist_ok=True)
    verdict=out/'verdict.json'
    if verdict.exists():parser.error('output already contains a verdict; choose a new evidence directory')
    paths=[args.runtime_hsp.resolve(),args.guest_hap.resolve()]
    def hashes():return [hashlib.sha256(path.read_bytes()).hexdigest() for path in paths]
    expected=hashes();results=[]
    def accept(evidence):
        result=json.loads((evidence/'result.json').read_text())
        packages=json.loads((evidence/'packages.json').read_text())
        if [x['sha256'] for x in packages]!=expected:raise RuntimeError('evidence uses different signed packages')
        if result.get('device',args.device)!=args.device:raise RuntimeError('evidence uses a different device')
        if not result.get('privateRequested'):raise RuntimeError('legacy evidence cannot count as a private cold start')
        if 'graphicsAbi=elf-raw-v1' not in (evidence/'hilog.txt').read_text():raise RuntimeError('corrected graphics ABI marker is missing')
        results.append({'evidence':str(evidence),'result':result})
        verdict.write_text(json.dumps({'requestedColdStarts':args.count,'completedColdStarts':len(results),
            'passedColdStarts':sum(bool(x['result']['passed']) for x in results),
            'complete':len(results)==args.count and all(x['result']['passed'] for x in results),
            'packages':[{'path':str(p),'sha256':sha} for p,sha in zip(paths,expected)],
            'results':results,'fullTwoAppAcceptance':False},indent=2)+'\n')
        if not result['passed']:raise RuntimeError('cold start failed; fixed-package gate did not pass')
        print(json.dumps({'trial':len(results),'passed':True,'pid':result['pid'],'seconds':result['observedSeconds']}),flush=True)
    if args.first_evidence:accept(args.first_evidence.resolve())
    while len(results)<args.count:
        if hashes()!=expected:raise RuntimeError('a local signed package changed during the gate')
        trial=out/f'cold-{len(results)+1:02d}'
        with (out/f'cold-{len(results)+1:02d}.log').open('w') as log:
            command=[sys.executable,str(ROOT/'tools/verify_private_guest_frame.py'),'--device',args.device,
                '--no-install','--runtime-hsp',str(paths[0]),'--guest-hap',str(paths[1]),'--output',str(trial)]
            status=subprocess.run(command,cwd=ROOT,stdout=log,stderr=subprocess.STDOUT)
        if not (trial/'result.json').exists():raise RuntimeError('observer did not produce a result; inspect launch and observer logs')
        accept(trial)
        if status.returncode:raise RuntimeError('observer command failed after producing a result')
    if hashes()!=expected:raise RuntimeError('a local signed package changed during the gate')

if __name__=='__main__':main()
