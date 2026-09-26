//! Reserved for Phase 4 (`docs/ROADMAP.md`). Un-ignore and fill in once the
//! Doris connector exists and `docker/docker-compose.test.yml` grows a
//! `doris-fe`/`doris-be` service pair. Exists now, empty, so Phase 4 starts
//! by extending a known harness shape instead of inventing one under
//! deadline — see `docs/TESTING.md §6`.

#[test]
#[ignore = "Phase 4: Doris connector not yet implemented"]
fn doris_smoke_placeholder() {
    unimplemented!("wire up a Doris container + MySQL-protocol connectivity check here");
}
