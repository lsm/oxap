#!/usr/bin/env python3
"""Check that the PTY driver can find a marker around a split color escape."""

import argparse
from pathlib import Path
import runpy
import sys


def main():
    root = Path(__file__).resolve().parents[4]
    driver = runpy.run_path(str(root / "scripts/tui-pty-driver.py"))
    child = """
import os
import sys
import termios

settings = termios.tcgetattr(0)
settings[3] &= ~termios.ECHO
termios.tcsetattr(0, termios.TCSANOW, settings)
os.write(1, b'autocompact: \\x1b[38;5;')
sys.stdin.readline()
os.write(1, b'250mauto\\x1b[0m')
sys.stdin.readline()
"""
    args = argparse.Namespace(binary=sys.executable, width=100, height=30, fixture_text="")
    session = driver["PtySession"](args, use_fixture=False, argv=["-u", "-c", child])
    try:
        session.wait_for(b"autocompact:", 3, "first part of the reply")
        session.send(b"\n", "release the remaining color escape and reply")
        session.wait_for(b"autocompact: auto", 3, "the complete reply", since=0)
        print("PASS: found autocompact output across separate PTY reads")
    finally:
        session.close()


if __name__ == "__main__":
    main()
