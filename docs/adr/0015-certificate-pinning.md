# ADR-0015: Pin the server certificate beside the system trust store, not instead of it

**Status:** Proposed
**Date:** 2026-11-12
**Relates to:** ADR-0013 (remote server deployment), ADR-0014 (credentials in
the keychain), ADR-0006 (desktop app)
**Phase:** R5 / plan P4c

## Context

A manager that connects to a server it no longer shares a machine with needs a
way to say "this certificate, and not another one". The system trust store
answers "was this certificate issued by somebody I trust"; it does not answer
"is this the certificate *of my server*". A corporate CA that will issue a
certificate for any internal host, a compromised public CA, or a staging
self-signed certificate all pass the first question and fail the second.

So R5 adds pinning: after an out-of-band confirmation, a profile stores the
SHA-256 fingerprint of the server's leaf certificate. That raises two questions
this ADR answers, because the alternatives are not obvious and one of them looks
simpler than what was chosen.

## Decision

**1. The fingerprint is read by a separate `rustls` handshake; the pin is then
checked as an additional gate before any request.** The desktop's HTTP client is
`reqwest`, which on Windows uses the platform TLS backend (schannel) and never
exposes the peer certificate. Pinning through it would mean replacing the
platform verifier — which is precisely the "stop trusting the system store" move
this design refuses.

**2. A matching pin does not make an untrusted certificate trusted.** If the
system store rejects the certificate, the connection fails with `tls.invalid`
even when the fingerprint matches. Pinning adds a check; it never removes one.

**3. The verdict is cached per profile/URL/pin for the session.**

## Alternatives considered

1. **A custom `rustls` verifier on every request**, ignoring the platform store
   entirely. Rejected: it makes this app the sole judge of every corporate CA and
   every OS trust-store update, and it silently changes behaviour for users who
   never touch pinning. It also forces `reqwest` onto `rustls`, a much larger
   change than reading one certificate.
2. **`reqwest`'s `danger_accept_invalid_certs` plus a manual comparison** of the
   certificate obtained by some other means. Rejected: it disables verification
   on the connection that actually carries the password and the MDX results,
   which is worse than having no pin.
3. **Re-probe the certificate on every request.** Rejected: the Logs page polls
   the control plane every 1.5 s while Live is on, so this would open a TLS
   handshake per poll for a check whose answer changes only when the certificate
   does — i.e. when the operator deploys a new one and restarts the server.
4. **Trust on first use without confirmation** (pin whatever the first connection
   presented). Rejected: that pins the attacker in an interception that already
   happened, and it is the one variant that makes the feature actively harmful.
5. **Pin the intermediate or the public key rather than the leaf**. Rejected for
   v1: the leaf fingerprint is what an operator can read off the file they just
   deployed (`openssl x509 -noout -fingerprint -sha256`), which is the whole
   point of the confirmation step. SPKI pinning survives renewal but is
   materially harder to verify by hand.

## Consequences

**Makes easier**

- A self-signed staging certificate can be pinned without teaching the OS to
  trust it, and a corporate CA that issues for everything no longer limits the
  damage of a misissued certificate.
- The confirmation ritual is honest: the value shown is the value that gets
  stored only if the server still presents it when the user clicks, so a
  man-in-the-middle between display and click is detected rather than pinned.
- Clearing a pin returns the profile to "the system store decides" with no other
  change, so the feature is fully reversible from the UI.

**Makes harder / rules out**

- **The probe is a second connection.** It costs one handshake per profile per
  session, and it means the certificate is observed out of band from the request
  that uses it. TLS does not let an observer do better without owning the client's
  verifier, which alternative 1 rejects.
- **A renewed certificate is not detected mid-session.** The cached verdict
  survives until the app restarts, the pin changes, or the pin is cleared. That
  is the same window a resumed TLS session has, and deliberate: a pin that
  re-handshakes on every poll would make the Live view unusable. A deploy that
  changes the certificate is followed by a restart of the server, and the next
  app start re-checks.
- **Pinning cannot protect plaintext.** An `http://` profile with a pin is an
  error (`tls.pin_not_applicable`) rather than a no-op, because a pin the user
  believes in and the app ignores is worse than no pin.
- Adds `rustls` as a direct dependency of `rolap-desktop` (already in the
  workspace and in `rolap-server`), plus `rcgen` as a **dev**-dependency so the
  handshake can be tested against a generated certificate. Nothing new reaches
  the shipped binary, and nothing here touches the query path.

**Revisit if**

- `reqwest` gains a supported way to observe the peer certificate under the
  platform backend; the extra handshake would then be removable.
- A deployment needs pinning to survive routine certificate renewal without a UI
  step — that is SPKI pinning (alternative 5) and would supersede this ADR.

## Implementation notes

- `crates/rolap-desktop/src/tls.rs` is the whole feature: `fingerprint`,
  `normalize_fingerprint`, `presented_fingerprint`, `PinCache::verify`,
  `ensure_trusted`.
- The probe's verifier accepts every chain **and still verifies the handshake
  signature**, because accepting the certificate is not the same as skipping the
  proof that the peer holds its key. It records the end-entity bytes and the
  connection is thrown away.
- `ensure_trusted` is called from `commands::control_get/delete/post`,
  `execute_mdx` and `xmla_discover` through one `ensure_pin` helper, so the data
  plane is gated exactly like the control plane.
- `pin_server_certificate` re-probes before storing and fails with
  `tls.pin_changed_while_confirming` if the value moved — the confirmation is a
  comparison, not a formality.
- On Windows, a socket accepted from a non-blocking listener inherits that mode
  and rustls then aborts the handshake with `WSAECONNABORTED` (10053). The test
  server in `tls.rs` sets the accepted socket back to blocking; a production
  probe uses `TcpStream::connect_timeout`, which is blocking already. This cost a
  failing test to find and is recorded here so the next listener does not
  rediscover it.
