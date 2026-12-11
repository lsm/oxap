# A question the Rust agent asks, answered over the served hub

The native Rust agent session offers the model `request_user_input`. This
journey starts the real `oxap-rust-hub serve --config F` on multi-session stdio
with a temporary `HOME` and a throwaway `OXAP_KEYCHAIN_SERVICE`. A loopback
HTTP peer plays an OpenAI-compatible model that asks one single choice question,
then answers once it receives a tool result. No credential or network beyond
loopback is used.

```sh
(cd rust && cargo build -p oxap-serve --bin oxap-rust-hub)
python3 .claude/skills/verify/scripts/rust-served-user-input.py \
  --binary "$(python3 .claude/skills/verify/scripts/rust_workspace.py)/debug/oxap-rust-hub" \
  --output-dir "$EVIDENCE/rust-served-user-input"
```

Require every line to print `PASS` and the exit status to be 0. The lines must
show that the tool list names `request_user_input`; that the run reports
`user.input.requested` titled `Deploy`, with the question that set no
`required` sent as required; that the session state is `waiting_for_input`;
that an answer choosing an option not offered is refused while a valid one is
accepted; that the run reports `user.input.resolved` and `action.call.completed`
and then completes; and that the model's next request carries the answers as
`[{"question_id":"env","selected_option_ids":["prod"]}]`. The hub's stdout and
every model request are retained in the output directory.
