"""Exercise observer evidence/exit handling through a replayed HDC boundary."""
import contextlib
import importlib.util
import io
import itertools
import json
from pathlib import Path
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch
import zipfile

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tools'))
spec = importlib.util.spec_from_file_location('counter_observer', ROOT / 'tools/observe_dualcounter.py')
observer = importlib.util.module_from_spec(spec)
spec.loader.exec_module(observer)


class CounterObservationExit(unittest.TestCase):
    def observe(self, finished, stop_after):
        # Recorded terminal identity/status from renderer-retire PID31809.
        # Package inspection and HDC are boundaries here; no device is mutated.
        state = {'handle': 1000, 'logicalPid': 1000, 'hostPid': 31809,
                 'running': not finished, 'finished': finished,
                 'status': 'dyld-returned-unexpectedly' if finished else 'running',
                 'appExecuted': True, 'validFrameCount': 15}
        calls = []
        module, ability = 'guest_fixture', 'GuestFixtureAbility'

        def hdc(args, **kwargs):
            command = args[3:]
            calls.append(command)
            if command[:3] == ['shell', 'bm', 'dump']:
                text = json.dumps({'versionCode': 1000041, 'hapModuleInfos': [{'name': module}]})
            elif command[:2] == ['shell', 'ps']:
                text = 'PID ARGS\n31809 fun.oboard.hamintosh\n'
            elif command[:2] == ['shell', 'hilog']:
                text = '11-18 11:59:04.353 31809 31809 I app/ManagedGuestState: ' + json.dumps(state)
            else:
                text = ''
            return subprocess.CompletedProcess(args, 0, text, '')

        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            hap = root / f'apps/{module}/build/default/outputs/default/{module}-default-signed.hap'
            hap.parent.mkdir(parents=True)
            with zipfile.ZipFile(hap, 'w') as archive:
                archive.writestr('module.json', json.dumps({
                    'app': {'bundleName': observer.HOST, 'versionCode': 1000041},
                    'module': {'name': module}}))
            output = root / 'evidence'
            clock = itertools.count(0, .2)
            with patch.object(observer, 'ROOT', root), \
                 patch.object(observer, 'APPS', {'A': (module, ability)}), \
                 patch.object(observer, 'inspect_guest_package', return_value={'sourceImageUuid': 'fixture'}), \
                 patch.object(observer.shutil, 'disk_usage', return_value=SimpleNamespace(free=9 * 1024**3)), \
                 patch.object(observer.subprocess, 'run', side_effect=hdc), \
                 patch.object(observer.time, 'monotonic', side_effect=lambda: next(clock)), \
                 patch.object(observer.time, 'sleep'), contextlib.redirect_stdout(io.StringIO()):
                if finished:
                    with self.assertRaisesRegex(RuntimeError, 'guest finished during observation'):
                        observer.run('fixture', output, 1, False, stop_after=stop_after)
                else:
                    observer.run('fixture', output, 1, False, stop_after=stop_after)
            result = json.loads((output / 'observation.json').read_text())
            self.assertEqual(result['states']['1000']['status'], state['status'])
            self.assertTrue((output / 'hilog.txt').is_file())
            self.assertTrue(any(c[:2] == ['shell', 'snapshot_display'] for c in calls))
            self.assertFalse(any(c[:3] == ['shell', 'aa', 'start'] for c in calls))
            self.assertEqual(any(c[:3] == ['shell', 'aa', 'force-stop'] for c in calls), stop_after)
            return result

    def test_terminal_guest_saves_evidence_and_fails_without_restart(self):
        result = self.observe(True, False)
        self.assertEqual(result['observationEndReason'], 'guest-finished')
        self.assertTrue(result['guestFinishedDuringObservation'])
        self.assertNotIn('intentionallyStoppedAfterBoundedDiagnostic', result)

    def test_requested_cleanup_runs_before_terminal_failure(self):
        result = self.observe(True, True)
        self.assertTrue(result['intentionallyStoppedAfterBoundedDiagnostic'])

    def test_elapsed_observation_does_not_claim_guest_termination(self):
        result = self.observe(False, False)
        self.assertEqual(result['observationEndReason'], 'duration-elapsed')
        self.assertFalse(result['guestFinishedDuringObservation'])


if __name__ == '__main__':
    unittest.main()
