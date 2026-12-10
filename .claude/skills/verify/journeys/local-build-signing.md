# Journey: sign a local macOS build

On macOS, run from the repository root with the verification mutex held:

```sh
bash .claude/skills/verify/scripts/local-build-signing.sh; echo "exit=$?"
```

Expect exit 0, the new setting in `make help`, zero matches for the retired
setting in help and the expanded signing recipe, and one match for the stable
signing identifier. The build uses an ad hoc signature, which requires no
signing certificate or Keychain access.
