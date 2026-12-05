# Pinned Hermes run selection

Follow shared isolation and mutex setup in `SKILL.md`. Obtain the source
archive for the commit recorded in `harnesses/hermes.json`. In the extracted
source directory, prepare the locked dependencies using
`uv sync --frozen --no-install-project --python 3.14`. Set `HERMES_SOURCE`
to that source directory and `HERMES_PYTHON` to the virtual environment's
Python executable. On macOS, the source directory, interpreter and virtual
environment must be outside the real home, which the sandbox blocks.

From the OXAP repository root, run:

```sh
python3 research/hermes-run-selection-probe.py "$HERMES_SOURCE" "$HERMES_PYTHON"
```

Require exit 0 and four matching source blobs. The gateway must create a
lazy session, list `read_file`, list the enabled fixture by name while
omitting the disabled fixture, and reject all five selection inputs with
code 4000. Disabling the profile's file toolset must appear in a later
`tools.list` read. Require an empty session transcript and gateway exit 0.
