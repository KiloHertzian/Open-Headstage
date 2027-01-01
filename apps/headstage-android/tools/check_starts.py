#!/usr/bin/env python3
"""On an emulator with the app installed: nothing but the adb MEASURE command
starts sound without a tap. It plays the test tune, so it refuses a real phone.

check_starts.py <adb> <emulator serial>
"""

import re
import subprocess
import sys
import time

PKG = "org.openheadstage.app"
FROM_HISTORY = "0x00100000"


def main():
    adb, serial = sys.argv[1], sys.argv[2]
    if not serial.startswith("emulator-"):
        sys.exit("emulators only")

    def shell(command):
        run = subprocess.run([adb, "-s", serial, "shell", command], capture_output=True, text=True, check=True)
        return run.stdout

    def playing():
        media = shell("dumpsys media_session")
        at = media.find("headstage " + PKG)
        return at >= 0 and re.search(r"state=PlaybackState \{state=(PLAYING|3\b)", media[at : at + 1500]) is not None

    failed = False
    for label, activity, extra, want in (
        ("MEASURE sent to the main screen", "MainActivity", "", False),
        ("MEASURE repeated from Recents", "MeasureStart", "-f " + FROM_HISTORY, False),
        ("MEASURE from adb", "MeasureStart", "", True),
    ):
        shell(f"am force-stop {PKG}")
        shell(f"am start -n {PKG}/.{activity} -a {PKG}.MEASURE {extra}")
        time.sleep(5)
        got = playing()
        failed |= got != want
        print(f"{label:34} playing {got!s:5}  {'ok' if got == want else 'FAIL'}")
    shell(f"am force-stop {PKG}")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
