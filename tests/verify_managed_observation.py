import importlib.util
from pathlib import Path
import unittest
spec=importlib.util.spec_from_file_location('frame_observer',Path(__file__).resolve().parents[1]/'tools/verify_private_guest_frame.py')
module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module)
class Observation(unittest.TestCase):
    def test_frame_arrives_before_periodic_state(self):
        frame={'guestSessionId':1000,'presented':True}
        state={'handle':1000,'logicalPid':1000,'hostPid':23342,'running':True,'appExecuted':True,'validFrameCount':0,'finished':False,'stopRequested':False}
        self.assertFalse(module.managed_observation_ready('23342',frame,state))
        state['validFrameCount']=1
        self.assertTrue(module.managed_observation_ready('23342',frame,state))
        self.assertFalse(module.managed_observation_ready('23343',frame,state))
        self.assertFalse(module.managed_observation_ready('23342',dict(frame,guestSessionId=1001),state))
        self.assertFalse(module.managed_observation_ready('23342',dict(frame,presented=False),state))
        self.assertFalse(module.managed_observation_ready('23342',frame,dict(state,stopRequested=True)))
if __name__=='__main__':unittest.main()
