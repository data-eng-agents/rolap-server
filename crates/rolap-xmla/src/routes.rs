//! Axum routes (Phase 3 Step 3.4).
//!
//! `POST /xmla` SOAP dispatch (Discover vs Execute) + fault mapping
//! (`Unauthorized` → Excel credential-prompt shape). Stateless: no
//! server-side sessions (the eMondrian session race in `test-workspace`
//! is the cautionary tale). See `PLAN.md` Step 3.4.
