#!/usr/bin/env python3
"""Cold-start the registered DualCounter pair and exercise foreground switching."""

import argparse
import json
from pathlib import Path
import re
import signal
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
HOST = 'fun.oboard.harmonios'
HDC = '/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony/toolchains/hdc'
GUESTS = {'A': 'org.harmonios.dualcounter.a', 'B': 'org.harmonios.dualcounter.b'}


def exercise(device, output, duration):
    def run(command):
        return subprocess.run(command, check=True, capture_output=True, text=True, timeout=25).stdout

    def hdc(*command):
        return run([HDC, '-t', device, *command])

    def launch(tag):
        return run([ROOT / 'artifacts/bin/harmonios', 'run', GUESTS[tag], '--device', device]).strip()

    def record(event, **fields):
        line = json.dumps({'event': event, **fields})
        with (output / 'samples.ndjson').open('a') as stream:
            stream.write(line + '\n')
        print(line, flush=True)

    def receipts():
        rows = []
        for line in (output / 'http.ndjson').read_text().splitlines():
            try:
                rows.append(json.loads(line))
            except json.JSONDecodeError:
                continue  # The server may still be writing the last line.
        return rows

    def ticks():
        result = {guest: None for guest in GUESTS}
        for row in receipts():
            tag = row.get('guest')
            if tag in GUESTS:
                result[tag] = max(result[tag] or 0, row['ticks'])
        return result

    def snapshot(pid, name):
        if hdc('shell', 'pidof', HOST).strip() != pid:
            raise RuntimeError('host PID changed during the run')
        log = hdc('shell', 'hilog', '-x', '-P', pid, '-T', 'ManagedGuestState')
        (output / f'{name}.log').write_text(log)
        states = {}
        for line in log.splitlines():
            match = re.search(r'guest=(\S+) module=\S+ state=(\{.*\})$', line)
            if not match or match[1] not in GUESTS.values():
                continue
            value = json.loads(match[2])
            if value.get('hostPid') == int(pid):
                states[match[1]] = {key: value.get(key) for key in (
                    'handle', 'status', 'running', 'finished', 'terminalSignal',
                    'surfaceVisible', 'validFrameCount')}
        return states

    def wait_for_guest(pid, tag):
        deadline = time.monotonic() + 130
        while time.monotonic() < deadline:
            state = snapshot(pid, f'startup-{tag}').get(GUESTS[tag], {})
            if state.get('finished') or state.get('terminalSignal'):
                raise RuntimeError(f'{tag} terminated during startup: {state}')
            if (state.get('running') and state.get('surfaceVisible')
                    and state.get('validFrameCount') and ticks()[tag] is not None):
                return state['handle']
            time.sleep(5)
        raise RuntimeError(f'{tag} never produced a visible frame and an HTTP receipt')

    with (output / 'http.ndjson').open('w') as http_log:
        server = subprocess.Popen(
            [sys.executable, ROOT / 'probes/DualGuestAcceptance/server.py',
             '--max-seconds', str(duration + 320)],
            stdout=http_log, stderr=subprocess.STDOUT)
        try:
            deadline = time.monotonic() + 5
            while not any(row.get('type') == 'listening' for row in receipts()):
                if server.poll() is not None or time.monotonic() >= deadline:
                    raise RuntimeError('could not bind DualCounter HTTP service; inspect http.ndjson')
                time.sleep(.2)
            stop = hdc('shell', 'aa', 'force-stop', HOST)
            record('cold-start', response=stop.strip())
            record('open', tag='A', response=launch('A'))
            pid = hdc('shell', 'pidof', HOST).strip()
            if not pid.isdecimal():
                raise RuntimeError('could not identify the new shared host')
            handles = {GUESTS['A']: wait_for_guest(pid, 'A')}
            record('open', tag='B', response=launch('B'))
            handles[GUESTS['B']] = wait_for_guest(pid, 'B')
            if len(set(handles.values())) != 2:
                raise RuntimeError('the two guests did not have distinct handles')

            began = time.monotonic()
            previous_ticks = ticks()
            for index in range(1, duration // 30 + 2):
                foreground = 'A' if index % 2 else 'B'
                record('switch', foreground=foreground, response=launch(foreground))
                time.sleep(30)
                states = snapshot(pid, f'switch-{index:02}')
                current_ticks = ticks()
                record('sample', hostPid=int(pid), states=states, ticks=current_ticks,
                       elapsedSeconds=round(time.monotonic() - began, 2))
                if any(guest not in states or states[guest]['handle'] != handle
                       or not states[guest]['running'] or states[guest]['finished']
                       or states[guest]['terminalSignal'] != 0 for guest, handle in handles.items()):
                    raise RuntimeError('a guest was missing, replaced, or terminal after a switch')
                if any(states[guest]['surfaceVisible'] != (tag == foreground)
                       for tag, guest in GUESTS.items()):
                    raise RuntimeError('observed foreground did not match the switched App')
                if any(current_ticks[tag] is None or current_ticks[tag] <= previous_ticks[tag]
                       for tag in GUESTS):
                    raise RuntimeError('both original guests must show renewed timer and HTTP evidence')
                previous_ticks = current_ticks
                if time.monotonic() - began >= duration:
                    record('duration-elapsed', hostPid=int(pid), switches=index)
                    break
        except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
            record('failed', reason=str(error))
            return 1
        finally:
            if server.poll() is None:
                server.send_signal(signal.SIGINT)
                try:
                    server.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    server.terminate()
                    server.wait(timeout=5)
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--device', required=True)
    parser.add_argument('--output', required=True, type=Path)
    parser.add_argument('--seconds', type=int, default=600)
    args = parser.parse_args()
    if not 30 <= args.seconds <= 1800:
        parser.error('--seconds must be 30..1800')
    args.output.mkdir(parents=True)
    return exercise(args.device, args.output, args.seconds)


if __name__ == '__main__':
    sys.exit(main())
