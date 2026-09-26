//! Loader + validator tests (Phase 1 Step 1.3).
//!
//! The valid case is the real `schemas/examples/sales_cube.yaml` contract
//! file; broken cases are fixtures asserting the exact rule id that fires.

use rolap_semantic::{rbac::Access, Error, SemanticModel};

fn rules_of(result: Result<SemanticModel, Error>) -> Vec<&'static str> {
    match result {
        Ok(_) => panic!("expected validation failure"),
        Err(Error::Validation(errs)) => errs.iter().map(|e| e.rule).collect(),
        Err(e) => panic!("expected Validation errors, got: {e}"),
    }
}

#[test]
fn example_schema_loads_and_validates() {
    let model = SemanticModel::load_file("../../schemas/examples/sales_cube.yaml")
        .expect("example must load");
    assert_eq!(model.cubes.len(), 1);
    assert_eq!(model.cubes[0].name, "Sales");
    assert_eq!(model.cubes[0].measures.len(), 3);
    assert_eq!(model.cubes[0].dimensions.len(), 2);
}

#[test]
fn duplicate_measure_names_fire_rule() {
    assert!(rules_of(SemanticModel::load_file(
        "tests/fixtures/dup-measure-names.yaml"
    ))
    .contains(&"unique-measure-names"));
}

#[test]
fn calculated_without_expression_fires_rule() {
    assert!(rules_of(SemanticModel::load_file(
        "tests/fixtures/calculated-without-expression.yaml"
    ))
    .contains(&"calculated-requires-expression"));
}

#[test]
fn plain_without_column_fires_rule() {
    assert!(rules_of(SemanticModel::load_file(
        "tests/fixtures/plain-without-column.yaml"
    ))
    .contains(&"plain-requires-column"));
}

#[test]
fn role_unknown_dimension_fires_rule() {
    assert!(rules_of(SemanticModel::load_file(
        "tests/fixtures/role-unknown-dimension.yaml"
    ))
    .contains(&"role-dimension-exists"));
}

#[test]
fn empty_grain_fires_rule() {
    assert!(
        rules_of(SemanticModel::load_file("tests/fixtures/empty-grain.yaml"))
            .contains(&"required-grain")
    );
}

#[test]
fn duplicate_level_names_fire_rule() {
    assert!(rules_of(SemanticModel::load_file(
        "tests/fixtures/dup-level-names.yaml"
    ))
    .contains(&"unique-level-names"));
}

#[test]
fn missing_file_names_path() {
    match SemanticModel::load_file("tests/fixtures/does-not-exist.yaml") {
        Err(Error::Io { path, .. }) => assert!(path.contains("does-not-exist")),
        other => panic!("expected Io error, got: {other:?}"),
    }
}

#[test]
fn bad_predicate_syntax_fires_rule() {
    assert!(rules_of(SemanticModel::load_file(
        "tests/fixtures/bad-predicate-syntax.yaml"
    ))
    .contains(&"role-predicate-valid"));
}

#[test]
fn predicate_unknown_attribute_fires_rule() {
    assert!(rules_of(SemanticModel::load_file(
        "tests/fixtures/predicate-unknown-attribute.yaml"
    ))
    .contains(&"role-predicate-valid"));
}

#[test]
fn access_splits_unknown_unrestricted_restricted() {
    let model = SemanticModel::load_file("../../schemas/examples/sales_cube.yaml").unwrap();
    let cube = model.cube("Sales").unwrap();
    assert_eq!(cube.access("Nobody"), Access::Deny);
    assert!(matches!(
        cube.access("RegionalManager"),
        Access::Restricted(_)
    ));

    let admin = SemanticModel::load_str(
        "cube:\n  name: Tiny\n  datasource: x\n  fact_table: f\n  grain: g\n  roles:\n    - name: Admin\n",
        "tiny.yaml",
    )
    .unwrap();
    assert_eq!(
        admin.cube("Tiny").unwrap().access("Admin"),
        Access::Unrestricted
    );
}
