# Shell killed-job wake

Run the tools unit group on the designated test host:

```sh
zig build --build-file zig/build.zig test-unit-tools -Doptimize=ReleaseSafe --summary all
```

The killed-job wake test writes `error` with no newline, so no scan before
the kill can match it. It waits until those bytes are in the output file,
installs the rule, and checks no notice is waiting. `ShellJob` kill joins
the job's watcher and output copier before it returns, so the final scan,
which treats the unterminated last line as complete, has already run when
the test checks again. Nothing after the kill waits on wall-clock time, and
nothing depends on the shell running a trap inside the kill grace.

To repeat it, add `.filters = &.{"a job the model killed"}` to the
`tools_shell_test` `addTest` in a scratch copy of `zig/build.zig`, build the
group once, then run the newest `zig/.zig-cache/o/*/test` binary in a loop and
count failures. Require zero.

To show the test is not vacuous, change `owesWake` to return
`self.wake != null` and rebuild: the test must fail. Restore it afterwards.

Require exit 0 and an explicit passing test count.
