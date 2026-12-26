"""Developer ID signing and notarization using credentials in the Keychain."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time


def run(*args):
    subprocess.run([str(arg) for arg in args], check=True)


def staple_ticket(path):
    """Retry ticket delivery network failures without relaxing verification."""
    command = ["xcrun", "stapler", "staple", str(path)]
    for attempt in range(5):
        result = subprocess.run(command, text=True, capture_output=True)
        output = result.stdout + result.stderr
        print(output, end="", flush=True)
        if result.returncode == 0:
            return
        # Error 68 can have non-network causes; retry only diagnosed URL errors.
        if result.returncode != 68 or "NSURLErrorDomain" not in output or attempt == 4:
            raise subprocess.CalledProcessError(result.returncode, command, output=output)
        delay = min(10 * 2 ** attempt, 60)
        print(f"Apple ticket network failure; retrying in {delay}s", flush=True)
        time.sleep(delay)


class Signing:
    def __init__(self, identity, profile):
        self.identity = identity
        self.profile = profile

    @classmethod
    def from_env(cls, required=False):
        identity = os.environ.get("APPLE_SIGNING_IDENTITY")
        profile = os.environ.get("APPLE_NOTARY_PROFILE")
        if identity is None and profile is None and not required:
            return None
        if not identity or not identity.startswith("Developer ID Application: ") or not profile or not profile.strip():
            raise ValueError("Set APPLE_SIGNING_IDENTITY (Developer ID Application) and APPLE_NOTARY_PROFILE (notarytool Keychain profile)")
        return cls(identity, profile)

    def sign(self, path, runtime=False):
        args = ["codesign", "--force", "--timestamp", "--sign", self.identity]
        if runtime:
            args += ["--options", "runtime"]
        run(*args, path)

    def notarize(self, upload, staple):
        args = ["xcrun", "notarytool", "submit", str(upload),
                "--keychain-profile", self.profile, "--wait", "--output-format", "json"]
        if os.environ.get("APPLE_NOTARY_KEYCHAIN"):
            args += ["--keychain", os.environ["APPLE_NOTARY_KEYCHAIN"]]
        print(f"Submitting to Apple: {upload}", flush=True)
        result = subprocess.run(args, text=True, capture_output=True)
        if result.returncode:
            raise RuntimeError(f"Notarization failed: {result.stdout}\n{result.stderr}")
        response = json.loads(result.stdout)
        print(json.dumps(response), flush=True)
        if response.get("status") != "Accepted":
            raise RuntimeError("Apple did not accept the upload; do not distribute this output")
        staple_ticket(staple)
        run("xcrun", "stapler", "validate", staple)

    def app(self, app):
        # Sign nested code before sealing the outer app.
        binaries = app / "Contents/MacOS"
        for library in sorted(binaries.glob("*.dylib")):
            self.sign(library, runtime=True)
        self.sign(binaries / "inkstone-mcp", runtime=True)
        self.sign(app, runtime=True)
        run("codesign", "--verify", "--deep", "--strict", "--verbose=2", app)
        with tempfile.TemporaryDirectory() as directory:
            archive = Path(directory) / "notarization.zip"
            run("ditto", "-c", "-k", "--keepParent", app, archive)
            self.notarize(archive, app)
        run("spctl", "--assess", "--type", "execute", "--verbose=2", app)

    def dmg(self, dmg):
        self.sign(dmg)
        self.notarize(dmg, dmg)
        run("codesign", "--verify", "--strict", dmg)
        run("spctl", "--assess", "--type", "open", "--context",
            "context:primary-signature", "--verbose=2", dmg)
