"""Push notifications through APNs. Off unless these are set:

    MB_APNS_KEY       path to the .p8 key from developer.apple.com (Keys > APNs)
    MB_APNS_KEY_ID    the key's 10-character id
    MB_APNS_TEAM_ID   your team id
    MB_APNS_TOPIC     the app's bundle id (default ai.aurelio.dailies)

APNs needs a paid Apple Developer account. Without one the app still refreshes
in the background and shows local notifications for new items.
"""

import json
import threading
import time
from pathlib import Path

from ..env import env


class Notifier:
    def __init__(self, key: str | None = None, key_id: str | None = None, team_id: str | None = None,
                 topic: str = "ai.aurelio.dailies"):
        self.key = Path(key).read_text(encoding="utf-8") if key and Path(key).exists() else None
        self.key_id, self.team_id, self.topic = key_id, team_id, topic
        self.enabled = bool(self.key and key_id and team_id)
        self._jwt: tuple[float, str] | None = None
        self._lock = threading.Lock()

    def _token(self) -> str:
        import jwt

        with self._lock:
            if self._jwt is None or time.time() - self._jwt[0] > 45 * 60:
                token = jwt.encode({"iss": self.team_id, "iat": int(time.time())}, self.key,
                                   algorithm="ES256", headers={"kid": self.key_id})
                self._jwt = (time.time(), token)
            return self._jwt[1]

    def send_async(self, *, conn_factory, title: str, body: str, data: dict | None = None,
                   member_id: int | None = None) -> None:
        """A push to every registered device, or only member_id's."""
        if not self.enabled:
            return
        threading.Thread(target=self._send, args=(conn_factory, title, body, data or {}, member_id),
                         daemon=True).start()

    def _send(self, conn_factory, title: str, body: str, data: dict, member_id: int | None = None) -> None:
        import httpx

        conn = conn_factory()
        try:
            devices = conn.execute("SELECT token, environment FROM push_devices"
                                   + (" WHERE member_id = ?" if member_id is not None else ""),
                                   (member_id,) if member_id is not None else ()).fetchall()
            payload = json.dumps({"aps": {"alert": {"title": title, "body": body}, "sound": "default",
                                          "thread-id": "board"}, **data})
            headers = {"authorization": f"bearer {self._token()}", "apns-topic": self.topic,
                       "apns-push-type": "alert"}
            with httpx.Client(http2=True, timeout=10) as client:
                for d in devices:
                    host = ("api.push.apple.com" if d["environment"] == "production"
                            else "api.sandbox.push.apple.com")
                    try:
                        r = client.post(f"https://{host}/3/device/{d['token']}", content=payload, headers=headers)
                    except httpx.HTTPError:
                        continue
                    if r.status_code in (400, 410) and "BadDeviceToken" in r.text or r.status_code == 410:
                        conn.execute("DELETE FROM push_devices WHERE token = ?", (d["token"],))
        finally:
            conn.close()


def from_env() -> Notifier:
    return Notifier(
        key=env("APNS_KEY"),
        key_id=env("APNS_KEY_ID"),
        team_id=env("APNS_TEAM_ID"),
        topic=env("APNS_TOPIC", "ai.aurelio.dailies"),
    )
