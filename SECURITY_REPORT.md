# Herald Security Review (code + Docker config)

Date: 2026-02-25

## Scope reviewed
- `docker-compose.yml`
- `Dockerfile`
- `config.yml`
- `src/main.rs`
- `scout/Dockerfile`
- `scout/src/main.rs`

## Findings

### 1) Docker socket mounted into Scout (High)
`scout` mounts `/var/run/docker.sock` (read-only). Even read-only socket access is sensitive and can expose container metadata/topology; depending on daemon/API behavior, this can become a strong pivot point.

**Current config:**
- `- /var/run/docker.sock:/var/run/docker.sock:ro`

**Recommendation:**
- Prefer a Docker socket proxy with strict allowlist, or isolate Scout strongly.
- Keep Scout non-public if possible (see finding #2).

---

### 2) Scout API exposed to host network (Medium)
Scout is published on host port `55101:8081`, exposing route inventory externally to the host/LAN.

**Risk:** route enumeration / internal topology disclosure.

**Recommendation:**
- Remove host port publish for Scout unless needed externally.
- Keep Scout reachable only inside `herald-net`.

---

### 3) No TLS/auth at gateway edge (High if internet-exposed)
Gateway is exposed on `25565` and appears HTTP-only.

**Risk:** plaintext traffic, no client auth, easy abuse if internet-facing.

**Recommendation:**
- Add TLS termination (either in Pingora or trusted front proxy).
- Add auth/allowlist for admin-sensitive paths.

---

### 4) Host-header based subdomain routing is trust-sensitive (Medium)
Routing can use `Host` header-derived subdomain. `Host` is user-controlled at HTTP level.

**Risk:** route steering via crafted Host headers if not constrained by trusted ingress.

**Recommendation:**
- Enforce trusted hostnames / suffix allowlist.
- Optionally ignore Host-based routing unless behind known ingress.

---

### 5) Dynamic routes from Scout are implicitly trusted (Medium)
Gateway periodically fetches routes from Scout and merges them into active routing.

**Risk:** if Scout is compromised/misconfigured, gateway routing can be poisoned.

**Recommendation:**
- Add allowlist validation in Herald (allowed prefixes/domains/networks).
- Authenticate Scout responses (mTLS or signed payload / shared secret).

---

### 6) Container hardening defaults could be tighter (Low/Medium)
Runtime containers do not explicitly set:
- `read_only: true`
- `cap_drop: ["ALL"]`
- `security_opt: ["no-new-privileges:true"]`
- resource limits

**Recommendation:**
- Add least-privilege container security options where compatible.

---

### 7) Default route fallback to app1 (Low)
Unknown paths fall back to `app1` by config default.

**Risk:** accidental exposure of app1 endpoints on unexpected paths.

**Recommendation:**
- Consider explicit `404` default behavior for unknown routes unless intentional.

---

## Quick hardening priorities
1. Keep Scout internal-only (remove host port) and/or put behind socket proxy.
2. Add TLS at edge for Herald.
3. Add host allowlist + route allowlist checks in Herald.
4. Apply container hardening flags in compose.
