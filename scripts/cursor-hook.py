"""Forward Cursor lifecycle metadata to VibeOps without retaining prompt or tool arguments."""
import json
import os
from pathlib import Path
import sys
import time
import uuid

EVENTS = {"sessionStart", "sessionEnd", "beforeSubmitPrompt", "postToolUse", "stop"}
REASONS = {"completed", "aborted", "error", "window_close", "user_close"}


def forward(inbox: Path, event: str) -> None:
    if event not in EVENTS:
        return
    payload = json.loads(sys.stdin.buffer.read(1024 * 1024 + 1))
    session = payload.get("session_id") or payload.get("conversation_id")
    if not isinstance(session, str) or not session or len(session) > 160:
        return
    if payload.get("is_background_agent") is True:
        return
    reason = payload.get("status" if event == "stop" else "reason")
    record = {"session": session, "event": event, "reason": reason if reason in REASONS else ""}
    name = f"{time.time_ns():020d}-{uuid.uuid4().hex}"
    temporary = inbox / f"{name}.tmp"
    with temporary.open("x", encoding="utf-8") as file:
        json.dump(record, file)
    os.replace(temporary, inbox / f"{name}.json")


if __name__ == "__main__":
    event_name = sys.argv[2] if len(sys.argv) > 2 else ""
    try:
        forward(Path(sys.argv[1]), event_name)
    except (OSError, ValueError, TypeError, IndexError, AttributeError):
        pass
    print('{"continue":true}' if event_name == "beforeSubmitPrompt" else "{}")
