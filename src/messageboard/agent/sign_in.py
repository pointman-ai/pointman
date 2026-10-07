"""Signing an extension's account in from the apps (MB-216; James, thread 2850 [3021], shape in 2255
[3156]): a person taps Sign in on an extension's form, signs in on any device, pastes the code the page
shows, and the value goes into the vault without anyone seeing it.

- **`credential.sign_in`** {ext, form, label, person, sign_in}: the extension (`credentials.sign_in`)
  starts its sign-in and gives the link, which the job's result carries to the app.
- **`credential.code`** {ext, form, label, sign_in}: core gives the pasted code once (it keeps it in
  memory only); the extension (`credentials.code`) turns it into the value; the node seals that to
  every machine core names and stores it as the form's item for that label.
- **Never said:** the value goes from the extension straight into the seals. No message, result or log
  line has it, or the code.
"""

from __future__ import annotations

import logging
import re

from ..extensions.host import ExtensionError
from . import vault
from .client import ServerError

log = logging.getLogger(__name__)

KINDS = ["credential.sign_in", "credential.code"]
LABEL = re.compile(r"[a-z0-9][a-z0-9._-]{0,31}")


class SignInError(Exception):
    pass


class SignIns:
    def __init__(self, ext_jobs, client, machine: str, finish, counted=None):
        self.ext_jobs, self.client, self.machine, self._finish = ext_jobs, client, machine, finish
        self._counted = counted      # health reports again: the form's alert goes once the account's there

    def handle(self, req: dict) -> None:
        p = req.get("params") or {}
        try:
            if req["kind"] == "credential.sign_in":
                message, result = self.start(p)
            else:
                message, result = self.code(p)
            self._finish(req, "done", message, result)
        except (SignInError, ExtensionError) as e:
            self._finish(req, "failed", str(e)[:300])
        except ServerError as e:
            self._finish(req, "failed", f"the board: {str(e)[:200]}")
        except Exception:  # noqa: BLE001 - whatever it was, its text could hold part of the value
            log.exception("sign-in %s failed", p.get("sign_in"))
            self._finish(req, "failed", "couldn't finish the sign-in (the node's log has why)")

    def _form(self, p: dict):
        """The running extension, its form (one that signs in), and the vault item for the label."""
        ext_id, form_id = str(p.get("ext") or ""), str(p.get("form") or "")
        host = self.ext_jobs.hosts.get(ext_id)
        if host is None or host.state != "running":
            raise SignInError(f"{ext_id or 'that extension'} isn't running on {self.machine}")
        form = next((c for c in host.manifest.credentials if c.id == form_id), None)
        if form is None or not form.sign_in:
            raise SignInError(f"{host.manifest.extension.name} can't sign in {form_id or 'that'} by itself: "
                              "paste the value instead")
        label = str(p.get("label") or "").strip().lower()
        if form.labelled and not LABEL.fullmatch(label):
            raise SignInError("a label: lowercase letters, digits, . _ -")
        item = form.item.replace("{label}", label) if form.labelled else form.item
        return host, form, item

    def start(self, p: dict) -> tuple[str, dict]:
        host, form, item = self._form(p)
        got = host.call("credentials.sign_in", {"form": form.id, "label": str(p.get("label") or "").lower(),
                                                "person": p.get("person"), "session": str(p.get("sign_in") or "")},
                        timeout=90)
        url = (got or {}).get("url") if isinstance(got, dict) else None
        if not isinstance(url, str) or not url.startswith("https://"):
            raise SignInError(f"{host.manifest.extension.name} didn't give a sign-in link")
        prompt = str(got.get("prompt") or "Sign in, then paste the code the page shows.")[:200]
        return f"Open the link and sign in for {item}", {"url": url, "prompt": prompt, "item": item}

    def code(self, p: dict) -> tuple[str, dict]:
        host, form, item = self._form(p)
        sign_in = str(p.get("sign_in") or "")
        code = self.client.sign_in_code(sign_in, self.machine)
        if not code:
            raise SignInError("no code to give it: paste the code the page showed in the app")
        got = host.call("credentials.code", {"form": form.id, "session": sign_in, "code": code}, timeout=180)
        value = (got or {}).get("value") if isinstance(got, dict) else None
        if not isinstance(value, str) or not value:
            raise SignInError(f"{host.manifest.extension.name} didn't give a value")
        made = self.client.sign_in_secret(sign_in, item)
        number = int(str(made["id"]).rsplit("_", 1)[-1])
        seals = {t["machine"]: vault.seal(value.encode(), t["key"], number) for t in made.get("seal_to") or []}
        if not seals:
            raise SignInError("no machine to seal it to: approve one on Machines first")
        self.client.sign_in_seals(str(made["id"]), seals)
        try:
            # health stops asking for it at once, not at its next report (James, thread 2921 [3894]: the
            # Machines pane still said "No Claude account yet" after his sign-in)
            if self.ext_jobs.refresh_credentials() and self._counted is not None:
                self._counted()
        except Exception:  # noqa: BLE001 - only a count
            pass
        return f"{item} is in the vault, version {made.get('version')}", {"item": item, "version": made.get("version")}
