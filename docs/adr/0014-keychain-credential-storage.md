# ADR-0014: Credentials live in the OS keychain, referenced by the config

**Status:** Proposed
**Date:** 2026-11-12
**Relates to:** ADR-0013 (remote server deployment), ADR-0006 (desktop app),
ADR-0011 (control plane over HTTP)
**Phase:** R5 / plan P4

## Context

R1–R4 let ROLAP Manager point at a server it does not share, and R5 adds
multiple such servers (`server.profiles[]`). Each profile needs the HTTP Basic
password for `/xmla` and the control plane.

Today that password is written to `OlapAssist.yaml` in clear text
(`ServerCredentials.password`). The file sits next to the executable, is copied
into support tickets, and is one `git add -A` away from version control — the
AGENTS.md note about `OlapAssist.yaml` holding `studio`/`s3cret` is the concrete
instance of this. Scaling that to *n* profiles multiplies the exposure instead of
paying for it once.

Realistic alternatives considered:

1. **Keep clear text, encrypt the file with a machine-local key.** The key has
   to live somewhere readable by the same user, so it moves the problem rather
   than solving it, and a stolen file plus a stolen profile of the machine is
   still a stolen password. It also invents a crypto format this project would
   then own.
2. **Ask the user for the password every session.** Correct, but the manager is
   a long-lived desktop tool that polls a server for logs; a prompt per session
   is the kind of friction that trains people to paste the password into the
   config anyway.
3. **Store it in the config with a warning badge** (the plan's stated
   fallback). Kept as a *fallback*, never as the default — see Consequences.
4. **OS keychain**, keyed by profile name, with the YAML holding only a
   `credential_ref`.

Option 4 is chosen. The OS already has a purpose-built, audited store that
unlocks with the user's login session: Windows Credential Manager, the macOS
Keychain, and the Secret Service on Linux. `keyring` is the Rust crate that
wraps exactly those three behind one small trait, and it is already in the
transitive graph of nothing here — it is a genuinely new direct dependency, which
is why this ADR exists.

## Decision

Server credentials are stored in the OS keychain through the `keyring` crate,
keyed by profile name; `OlapAssist.yaml` holds only a `credential_ref`. When the
keychain is unavailable, the Settings page requires an explicit opt-in to store
the password in the config file and badges the profile for as long as it stays
there. There is never a silent fallback to clear text.

## Consequences

**Makes easier**

- A support ticket can carry `OlapAssist.yaml` without carrying a password.
- One credential store for all platforms instead of three conditional code paths
  in this repository.
- Deleting a profile deletes its keychain entry — the natural place to put
  "forget this server".
- The password stops being visible to anything that can read the project
  directory (backup agents, sync clients, a stray `cat` in a screen share).

**Makes harder / rules out**

- **Headless and CI machines have no keychain.** The Secret Service needs a
  D-Bus session and a unlocked keyring; a container has neither. This is why the
  explicit-credential fallback is kept rather than removed, and why every
  keychain call must return a *typed* failure the UI can explain instead of
  panicking or silently degrading.
- **The credential can now be absent at runtime** even though the config looks
  complete: the keychain may be locked, the entry deleted by the user, or the
  profile renamed without a migration. Reading a credential is therefore a
  fallible operation that must surface a remediation, not an `unwrap`.
- Adds a dependency with platform-native code to the desktop build. It is not on
  the query path and not in `rolap-server`, so the core engine is unaffected —
  the AGENTS.md rule about the query engine never gaining a license check is
  untouched by this.
- Rules out ever shipping a password in the config *by default*, including in
  examples and fixtures.

**Revisit if**

- `keyring`'s platform support regresses or its maintenance stops — the storage
  is behind a small trait in this codebase, so swapping the implementation is a
  contained change.
- A deployment target appears that has no keychain *and* no way to prompt (an
  unattended desktop kiosk); that would need a different answer than "ask the
  user".

## Implementation notes

- `keyring = "4"`: its default `v1` feature resolves to
  `windows-native-keyring-store` + `apple-native-keyring-store/keychain` +
  `zbus-secret-service-keyring-store` — the three platforms above and nothing
  else.
- `crates/rolap-desktop/src/credentials.rs` owns every keyring call
  (`KeychainStore`, the `CredentialStore` trait, `map_keyring_error`).
  `keyring::Error::NoEntry` maps to `keychain.missing_credential`, **not** to
  "keychain unavailable": the store is fine, the profile simply has no saved
  password, and sending the user to unlock a working keyring is how a message
  loses credibility. `NoStorageAccess`/`PlatformFailure`/`Ambiguous` map to
  `keychain.unavailable` with the unlock-or-opt-in remediation.
- Resolution order (`credentials::resolve`): keychain (when `credential_ref` is
  set) → config file (explicit opt-in, or a migrated pre-R5 config whose password
  was already there) → `credential.not_configured` /
  `keychain.missing_credential`. The middle step is what keeps an upgrade from
  breaking every existing install.
- `config.rs` never touches the keychain: `set_server_credentials` takes a
  `PasswordStorage` (`Keychain` | `ConfigFile`) that the command decides, which
  also keeps the config unit tests off the developer's credential manager.
- "Is the keychain usable?" is answered by a write/read/delete round-trip of a
  probe entry (`credentials::check_available`), not by the crate being present:
  a locked keyring only fails when something is written, and the Settings page
  needs to know *before* the user types a password.
