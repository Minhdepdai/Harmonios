import json
from pathlib import Path
import tempfile
import io
import unittest
from PIL import Image, ImageDraw

from run import events_from, report_is_current
from build import fixture_png
from Tools.analyze import component_box, features, changed_fraction


class EvidenceTests(unittest.TestCase):
    def test_event_identity_sequence_and_malformed_records(self):
        event = {"caseId": "uikit.button", "event": "buttonAction", "sequence": 3}
        line = "host: [HarmoniosProbe] " + json.dumps(event)
        records = events_from("\n".join([line, line, "[HarmoniosProbe] {bad}",
            '[HarmoniosProbe] {"caseId":"swiftui.button","sequence":1}']), "uikit.button")
        self.assertEqual(records, [event])

    def test_previous_run_and_other_guest_reports_are_rejected(self):
        report = {"target":{"bundleId":"org.example.a"}, "timestamp":100}
        self.assertTrue(report_is_current(report, "org.example.a", 99))
        self.assertFalse(report_is_current(report, "org.example.a", 101))
        self.assertFalse(report_is_current(report, "org.example.b", 99))
        self.assertFalse(report_is_current({}, "org.example.a", 0))

    def test_point_pixel_mapping_uses_recorded_window_and_target(self):
        events = [{"event": "geometry", "window": [50, 100]},
                  {"event": "target", "name": "primary", "rect": [10, 20, 20, 30]},
                  {"event": "target", "name": "state", "rect": [0, 0, 10, 10]}]
        self.assertEqual(component_box(events, (100, 200)), [20, 40, 60, 100])
        self.assertEqual(component_box(events, (100, 200), "state"), [0, 0, 20, 20])
        self.assertIsNone(component_box([], (100, 200)))

    def test_background_and_state_indicator_do_not_pass_component(self):
        with tempfile.TemporaryDirectory() as directory:
            image = Image.new("RGB", (100, 100), "red")
            ImageDraw.Draw(image).rectangle((20, 20, 79, 79), fill="white")
            path = Path(directory) / "fixture.png"
            image.save(path)
            events = [{"event": "geometry", "window": [100, 100]},
                      {"event": "target", "name": "primary", "rect": [20, 20, 60, 60]}]
            result = features("uikit.color", path, events, "/unused")
            self.assertEqual(result["status"], "feature-check-fail")
            ImageDraw.Draw(image).rectangle((20, 20, 79, 79), fill="red")
            image.save(path)
            self.assertEqual(features("uikit.color", path, events, "/unused")["status"], "feature-check-pass")

    def test_uniform_button_fill_does_not_count_as_a_title(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "button.png"
            Image.new("RGB", (100, 100), (0, 136, 254)).save(path)
            events = [{"event":"geometry", "window":[100,100]},
                      {"event":"target", "name":"primary", "rect":[0,0,100,100]}]
            result = features("uikit.button", path, events, "/must-not-run-ocr")
            self.assertEqual(result["status"], "feature-check-fail")
            self.assertTrue(result["flatInterior"])

    def test_shape_requires_clipped_corners(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "shape.png"
            events = [{"event":"geometry", "window":[100,100]}, {"event":"target","name":"primary","rect":[0,0,100,100]}]
            image = Image.new("RGB", (100,100), "green")
            # Use the same bright green as the actual fixture.
            image.paste((0,255,0),(0,0,100,100)); image.save(path)
            self.assertEqual(features("uikit.shape",path,events,"/unused")["status"], "feature-check-fail")
            image = Image.new("RGB",(100,100),"white")
            ImageDraw.Draw(image).rounded_rectangle((0,0,99,99),radius=20,fill=(0,255,0)); image.save(path)
            self.assertEqual(features("uikit.shape",path,events,"/unused")["status"], "feature-check-pass")

    def test_three_color_stripes_are_not_the_checker_asset(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "image.png"
            events = [{"event":"geometry", "window":[96,96]}, {"event":"target","name":"primary","rect":[0,0,96,96]}]
            image = Image.new("RGB",(96,96)); draw = ImageDraw.Draw(image)
            for i,color in enumerate([(255,0,0),(0,255,0),(0,0,255)]): draw.rectangle((i*32,0,i*32+31,95),fill=color)
            image.save(path)
            self.assertEqual(features("uikit.image",path,events,"/unused")["status"], "feature-check-fail")
            Image.open(io.BytesIO(fixture_png())).save(path)
            self.assertEqual(features("uikit.image",path,events,"/unused")["status"], "feature-check-pass")

    def test_split_fill_is_not_a_continuous_gradient(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "gradient.png"
            events = [{"event":"geometry", "window":[100,100]}, {"event":"target","name":"primary","rect":[0,0,100,100]}]
            image = Image.new("RGB",(100,100),"red"); ImageDraw.Draw(image).rectangle((50,0,99,99),fill="blue"); image.save(path)
            self.assertEqual(features("uikit.gradient",path,events,"/unused")["status"], "feature-check-fail")
            for x in range(100):
                for y in range(100): image.putpixel((x,y),(round(255*(1-x/99)),0,round(255*x/99)))
            image.save(path)
            self.assertEqual(features("uikit.gradient",path,events,"/unused")["status"], "feature-check-pass")

    def test_changes_outside_state_indicator_are_excluded(self):
        with tempfile.TemporaryDirectory() as directory:
            first, second = Path(directory) / "first.png", Path(directory) / "second.png"
            image = Image.new("RGB", (100, 100), "white")
            image.save(first)
            ImageDraw.Draw(image).rectangle((60, 60, 99, 99), fill="blue")
            image.save(second)
            self.assertEqual(changed_fraction(first, second, [0, 0, 50, 50]), 0)
            self.assertGreater(changed_fraction(first, second, [50, 50, 100, 100]), .5)


if __name__ == "__main__":
    unittest.main()
