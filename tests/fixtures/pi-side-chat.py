#!/usr/bin/env python3
"""Independent-process side-chat fixture; no model, tools, or saved history."""
import json
import os
import sys

def emit(record):
    print(json.dumps(record), flush=True)

for line in sys.stdin:
    command = json.loads(line)
    kind = command['type']
    data = {}
    if kind == 'fixture_review_exit':
        # A completed metered provider exchange, then a process crash *before* Pi settled.
        emit({'type': 'agent_end', 'messages': [{'role': 'assistant', 'usage': {'cost': {'total': 0.25}}}]})
        sys.exit(9)
    if kind == 'get_state':
        data = {'model': {'id': 'fixture-model'}, 'isStreaming': False, 'fixturePid': os.getpid()}
    if kind == 'get_entries':
        # This fixture has no disk history. Keep in-memory messages authoritative.
        continue
    if kind == 'prompt':
        emit({'type': 'agent_start'})
        for role, text in [('user', command['message']), ('assistant', 'Fixture answer: ' + command['message'])]:
            message = {'role': role, 'content': [{'type': 'text', 'text': text}]}
            emit({'type': 'message_start', 'message': message})
            emit({'type': 'message_end', 'message': message})
        emit({'type': 'agent_end'})
        emit({'type': 'agent_settled'})
        data = {'disposition': 'started'}
    emit({'type': 'response', 'id': command.get('id'), 'command': kind, 'success': True, 'data': data})
