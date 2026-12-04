#!/bin/sh
take() { IFS= read -r line || exit 0; }
take; printf '%s\n' '{"id":1,"jsonrpc":"2.0","result":{"agentCapabilities":{},"protocolVersion":1}}'
take; printf '%s\n' '{"id":2,"jsonrpc":"2.0","result":{"sessionId":"a/b c%d é"}}'
while take; do :; done
