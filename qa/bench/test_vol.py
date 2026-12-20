"""Tests for qa/bench/vol.py (ferrofire-qd6): python3 qa/bench/test_vol.py. Needs docker and the ff-rust:22.04 image; makes and removes one scratch volume."""
import hashlib, os, subprocess, sys, tempfile, unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import vol  # noqa: E402

TEST_VOL = "ff-qd6-test-vol"


class Vol(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        subprocess.run(["docker", "volume", "rm", "-f", TEST_VOL], capture_output=True)
        subprocess.run(["docker", "run", "--rm", "-v", f"{TEST_VOL}:/t", vol.IMG, "sh", "-c", "mkdir -p /t/release && printf hello > /t/release/bin"], check=True)

    @classmethod
    def tearDownClass(cls):
        subprocess.run(["docker", "volume", "rm", "-f", TEST_VOL], capture_output=True)

    def test_mnt_mounts_repo_then_build_volume(self):
        self.assertEqual(vol.MNT, ["-v", f"{vol.ROOT}:/src", "-v", f"{vol.VOL}:/src/target-linux"])
        self.assertTrue(vol.VOL.startswith("ff-target-"))

    def test_sha256_reads_a_file_in_the_volume(self):
        self.assertEqual(vol.sha256("release/bin", TEST_VOL), hashlib.sha256(b"hello").hexdigest())

    def test_export_copies_files_flat_into_dest(self):
        with tempfile.TemporaryDirectory() as d:
            vol.export(["release/bin"], d, TEST_VOL)
            self.assertEqual(open(f"{d}/bin", "rb").read(), b"hello")

    def test_export_rejects_duplicate_base_names(self):
        with self.assertRaises(ValueError):
            vol.export(["release/bin", "ctl/release/bin"], "/nonexistent", TEST_VOL)

    def test_missing_file_raises(self):
        with self.assertRaises(subprocess.CalledProcessError):
            vol.sha256("release/nope", TEST_VOL)


if __name__ == "__main__":
    unittest.main()
