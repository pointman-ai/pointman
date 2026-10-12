"""App Store Connect API for TestFlight (MB-119): a token from the .p8 key, then a few calls. Run with
`uv run --with pyjwt --with cryptography ios/Tools/testflight/asc.py …`.
  asc.py <key_id> <issuer_id> bundle <identifier> <name> [IOS|MAC_OS]  register a bundle id (prints seedId = team)
  asc.py <key_id> <issuer_id> apps                                      list apps
  asc.py <key_id> <issuer_id> builds <app_id>                           recent builds and their processing state
  asc.py <key_id> <issuer_id> group <app_id> <name>                     an internal group with every build
"""
import glob, json, os, sys, time, urllib.request, urllib.error
import jwt  # PyJWT, with cryptography

def token(kid, iss):
    path = glob.glob(os.path.expanduser(f"~/.appstoreconnect/private_keys/AuthKey_{kid}.p8"))[0]
    now = int(time.time())
    return jwt.encode({"iss": iss, "iat": now, "exp": now + 1100, "aud": "appstoreconnect-v1"},
                      open(path).read(), algorithm="ES256", headers={"kid": kid, "typ": "JWT"})

def call(t, method, path, body=None):
    req = urllib.request.Request("https://api.appstoreconnect.apple.com" + path, method=method,
                                 data=json.dumps(body).encode() if body else None,
                                 headers={"Authorization": f"Bearer {t}", "Content-Type": "application/json"})
    try:
        return json.loads(urllib.request.urlopen(req).read() or b"{}")
    except urllib.error.HTTPError as e:
        return {"http": e.code, "body": json.loads(e.read() or b"{}")}

kid, iss, cmd, *rest = sys.argv[1:]
t = token(kid, iss)
if cmd == "bundle":
    ident, name = rest[0], rest[1]
    platform = rest[2] if len(rest) > 2 else "IOS"
    have = call(t, "GET", f"/v1/bundleIds?filter[identifier]={ident}")
    if have.get("data"):
        d = have["data"][0]
    else:
        d = call(t, "POST", "/v1/bundleIds", {"data": {"type": "bundleIds", "attributes":
                 {"identifier": ident, "name": name, "platform": platform}}}).get("data", have)
    print(json.dumps({"id": d.get("id"), "identifier": d.get("attributes", {}).get("identifier"),
                      "seedId": d.get("attributes", {}).get("seedId")}))
elif cmd == "apps":
    for a in call(t, "GET", "/v1/apps?limit=50").get("data", []):
        print(a["id"], a["attributes"]["bundleId"], a["attributes"]["name"])
elif cmd == "builds":
    r = call(t, "GET", f"/v1/builds?filter[app]={rest[0]}&sort=-uploadedDate&limit=5")
    for b in r.get("data", []):
        a = b["attributes"]; print(b["id"], a["version"], a["processingState"], a["uploadedDate"])
elif cmd == "group":
    app, name = rest[0], rest[1]
    r = call(t, "POST", "/v1/betaGroups", {"data": {"type": "betaGroups", "attributes": {"name": name,
             "isInternalGroup": True, "hasAccessToAllBuilds": True},
             "relationships": {"app": {"data": {"type": "apps", "id": app}}}}})
    print(json.dumps(r)[:600])
