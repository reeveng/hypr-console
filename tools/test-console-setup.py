"""Non-privileged tests. All writes are confined to disposable trees."""
import contextlib
import io
import os
from pathlib import Path
import runpy
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
PROGRAM = ROOT/"files/usr/local/bin/console-setup"
SUPPORT = ROOT/"files/usr/local/share/console/setup"


def load(path):
    return runpy.run_path(str(path))["main"].__globals__


class SetupTests(unittest.TestCase):
    def setUp(self):
        tree = tempfile.TemporaryDirectory(dir=os.environ.get("TMPDIR",ROOT/"target"))
        self.addCleanup(tree.cleanup)
        self.root = Path(tree.name)
        self.s = load(PROGRAM)
        self.s.update(HOME=self.root/"home",STATE=self.root/"state",RELEASE=ROOT,
                      USER_FILES=ROOT/"files/home/@user@")
        self.device = dict(handheld=False,manager="sddm",battery=True,lid=True,gamepad=False,ram=4096)
        self.s.update(facts=lambda:self.device,status=lambda:self.device,first_stamp=lambda:self.root/"stamp")
        self.s["HOST"]["preset"] = lambda k: (self.root/k,"available")
        output = contextlib.redirect_stdout(io.StringIO())
        output.__enter__()
        self.addCleanup(output.__exit__,None,None,None)

    def test_device_recommendations_and_preservation(self):
        self.assertEqual(set(self.s["INITIAL"]),{key for key,*_ in self.s["ITEMS"]})
        for handheld in (True,False):
            self.device["handheld"] = handheld
            answers, reasons = self.s["recommendations"](self.device)
            self.assertEqual(answers["gtk"],not handheld)
            self.assertTrue(answers["delay"])
            self.assertFalse(any(answers[k] for k in ("zram","watches","login","pamac","freetube")))
            self.assertIn("8 GiB",reasons["zram"])
        self.device.update(lid=False,battery=False,manager="gdm")
        self.s["put"](self.s["HOME"]/".config/kdeglobals",b"[General]\n")
        answers, _ = self.s["recommendations"](self.device)
        self.assertFalse(answers["qt"] or answers["login"] or answers["delay"])

    def test_first_run_once_and_cancel_without_applying(self):
        with patch.object(self.s["sp"],"run",side_effect=AssertionError), patch("builtins.input",return_value="n") as ask:
            self.s["checklist"](True)
            self.s["checklist"](True)
            self.assertEqual(ask.call_count,1)
            self.s["checklist"]()
            self.assertFalse(self.s["preference_file"]().exists())
            self.assertFalse(self.s["HOME"].exists())

    def test_y_overrides_the_suggestion_only_after_confirmation(self):
        pending=[]
        self.s["apply"]=pending.append
        choices=["y"]+["n"]*(len(self.s["ITEMS"])-1)
        for confirmation in ("n","y"):
            with patch("builtins.input",side_effect=choices+[confirmation]):
                self.s["checklist"]()
        self.assertEqual(len(pending),1)
        self.assertEqual([k for k,v in pending[0].items() if v],["login"])

    def test_desktop_apply_repeat_and_undo(self):
        s=self.s
        before=b"[KFileDialog Settings]\nView Style=Detail\n"
        qt=s["HOME"]/".config/kdeglobals"
        s["put"](qt,before)
        s["put"](s["HOME"]/".librewolf/console/user.js",b"")
        apps=("gtk","qt","handlers","terminal","launchers")
        with patch.object(s["sp"],"run"):
            s["apply"](dict.fromkeys(apps,True))
            self.assertIn(b"View Style=Detail",qt.read_bytes())
            s["apply"](dict.fromkeys(apps,True))
            self.assertEqual(len(list(s["STATE"].glob("desktop-*"))),1)
            s["ask"]=lambda *_:True
            s["undo"]()
        self.assertEqual(qt.read_bytes(),before)
        self.assertFalse((s["HOME"]/".config/gtk-3.0/gtk.css").exists())

    def test_preset_enable_restore_and_preserve_custom(self):
        h=load(SUPPORT/"host.py")
        h.update(ETC=self.root/"etc",STATE=self.root/"state",trusted=lambda p:p.relative_to(self.root))
        h["STATE"].mkdir()
        for key,(rel,active) in h["PRESETS"].items():
            seed=(ROOT/"files/etc"/rel).read_text()
            for line in active.splitlines():
                self.assertIn(line,seed)
        path=h["ETC"]/h["PRESETS"]["delay"][0]
        path.parent.mkdir(parents=True)
        path.write_text("# custom note\n")
        path.chmod(0o644)
        h["change"]("delay",False)
        self.assertIn("InhibitDelayMaxSec=15",path.read_text())
        h["change"]("delay",True)
        self.assertEqual(path.read_text(),"# custom note\n")
        path.write_text("[Login]\nInhibitDelayMaxSec=20\n")
        h["change"]("delay",False)
        self.assertTrue(path.read_text().endswith("=20\n"))

    def test_display_manager_rollback_at_each_step(self):
        login=load(SUPPORT/"login.py")
        login.update(RELEASE=ROOT,ETC=self.root/"etc",STATE=self.root/"state",SDDM=self.root/"sddm.service",
                     USER="example",trusted=lambda p:p.relative_to(self.root))
        files=login["render"]()
        dm=login["DM"]
        self.assertEqual(list(files)[-1],dm)
        self.assertIn("login-window example",files[dm])
        self.assertNotIn("--autologin",files[dm])
        self.assertNotIn("bootctl","".join(files.values()))
        vendor=login["SDDM"]
        vendor.write_text("unchanged")
        manager=login["ETC"]/dm
        for rel in files:
            (login["ETC"]/rel).parent.mkdir(parents=True,exist_ok=True)
        manager.symlink_to(vendor)
        real=login["put"]
        for failure in [None,*files]:
            for rel,text in files.items():
                target=login["STATE"]/rel
                target.parent.mkdir(parents=True,exist_ok=True)
                target.write_text(text)
            (login["STATE"]/"original-link").write_text(str(vendor))
            def put(path,data):
                real(path,data)
                if failure and path==login["ETC"]/failure and not isinstance(data,Path):
                    raise OSError("injected")
            login["put"]=put
            if failure:
                with self.assertRaisesRegex(OSError,"injected"):
                    login["switch"](files)
            else:
                login["switch"](files)
                self.assertEqual(manager.read_text(),files[dm])
                login["revert"]()
            self.assertEqual(manager.readlink(),vendor)
            self.assertEqual(vendor.read_text(),"unchanged")
            self.assertFalse(any((login["ETC"]/name).exists() for name in list(files)[:-1]))


if __name__=="__main__":
    unittest.main()
