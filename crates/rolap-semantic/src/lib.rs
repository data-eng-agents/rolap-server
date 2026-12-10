//! Semantic metadata layer: cubes, dimensions, hierarchies, levels, measures, calculated members, relationships, grain semantics, roles. YAML schema loader.
//!
//! See `docs/ARCHITECTURE.md` for how this crate fits into the overall
//! system, and `docs/SPEC.md` for the v1 scope this crate is responsible
//! for implementing.
//!
//! The contract for these types is `schemas/examples/sales_cube.yaml` —
//! that file is illustrative of the target surface, and these types must
//! deserialize exactly its shape (see `PLAN.md` Step 1.2).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub mod rbac;
pub mod registry;

pub use registry::{
    CatalogEntry, CatalogRegistry, DatasourceConfig, DatasourceKind, DatasourceRegistry,
    DatasourceSummary, DEFAULT_CATALOG_NAME,
};

/// Placeholder error type for this crate. Validation/loader variants land
/// with Steps 1.3 (`PLAN.md`).
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Catch-all until crate-specific error variants are designed.
    #[error("not yet implemented: {0}")]
    NotImplemented(&'static str),
    /// File read failure.
    #[error("cannot read schema file {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    /// YAML syntax/structure failure (before semantic validation).
    #[error("invalid YAML in {path}: {message}")]
    Yaml { path: String, message: String },
    /// One or more semantic validation rules fired. Each names its rule.
    #[error("schema validation failed: {0:?}")]
    Validation(Vec<ValidationError>),
}

/// A single fired validation rule: which rule, where, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationError {
    /// Stable rule id, e.g. `"unique-measure-names"`.
    pub rule: &'static str,
    /// Location, e.g. `"cube Sales > measure 'X'"`.
    pub path: String,
    pub message: String,
}

impl ValidationError {
    fn new(rule: &'static str, path: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            rule,
            path: path.into(),
            message: message.into(),
        }
    }
}

/// Closed set of measure aggregations (see `PLAN.md` Step 1.2 — adding a
/// variant is a schema-surface change, not a quiet extension).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Aggregation {
    Sum,
    Count,
    CountDistinct,
    Min,
    Max,
    Avg,
}

/// Evaluation semantics for semi-additive balance/snapshot measures along
/// the cube's calendar dimension (ADR-0023).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SemiAdditiveMode {
    LastNonEmpty,
    LastPeriodDay,
    FirstNonEmpty,
}

/// Explicit fact↔dimension relationship (fan-out risk is first-class for
/// columnar engines without FK guardrails — see `docs/ARCHITECTURE.md` §3.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Relationship {
    ManyToOne,
    OneToMany,
    OneToOne,
}

/// Calendar grain extraction for a derived time-hierarchy level living on a
/// DATE / TIMESTAMP column (e.g. `orders.order_ts` without a separate dim_date).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimePart {
    Year,
    Quarter,
    Month,
    Day,
}

impl TimePart {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Year => "year",
            Self::Quarter => "quarter",
            Self::Month => "month",
            Self::Day => "day",
        }
    }
}

/// One level of a hierarchy (e.g. `Year` → column `year`, optionally derived
/// via `time_part`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Level {
    pub name: String,
    pub column: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_part: Option<TimePart>,
}

/// Named hierarchy of levels within a dimension (e.g. `Calendar`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hierarchy {
    pub name: String,
    #[serde(default)]
    pub levels: Vec<Level>,
}

/// How a dimension table joins to the fact table (or to `parent_dimension`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Join {
    pub fact_column: String,
    pub dim_column: String,
    pub relationship: Relationship,
}

/// Bridge-table specification for many-to-many (M2M) dimension relationships.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BridgeJoin {
    pub bridge_table: String,
    pub fact_column: String,
    pub bridge_fact_column: String,
    pub bridge_dim_column: String,
    pub dim_column: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight_column: Option<String>,
}

/// Declarative aggregate table / materialized view routing target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AggregateTable {
    pub name: String,
    pub table: String,
    #[serde(default)]
    pub grain_dimensions: Vec<String>,
    #[serde(default)]
    pub measures: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub measure_columns: BTreeMap<String, String>,
}

/// The caption of a dimension's `(All)` member: `All Products`, `All Times`.
///
/// One definition, because three layers must agree on it: `MDSCHEMA_MEMBERS`
/// advertises the member, MDX resolves `[Product].[All Products]` against it,
/// and the cellset emits it as the axis tuple a drill-down query returns
/// first. A disagreement between any two of them is a member that cannot be
/// joined to its own hierarchy.
pub fn all_member_caption(dimension: &str) -> String {
    format!("All {dimension}s")
}

/// A dimension: optional table + optional join + hierarchies (with optional
/// physical datasource override for DuckDB v2 cross-source federation).
///
/// When `table` or `join` is omitted (`None`), the dimension is degenerate
/// (attributes live directly on `cube.fact_table`, requiring no SQL join).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dimension {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub datasource: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub join: Option<Join>,
    /// Optional parent dimension name for multi-hop snowflake hierarchies
    /// (child joins onto `parent_dimension.effective_table()` rather than `fact_table`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_dimension: Option<String>,
    /// Optional bridge-table definition for many-to-many (M2M) dimensions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bridge: Option<BridgeJoin>,
    #[serde(default)]
    pub hierarchies: Vec<Hierarchy>,
    /// Marks this dimension as the cube's calendar dimension for
    /// period-over-period `offset` and `semi_additive` evaluation (ADR-0023).
    #[serde(default)]
    pub is_calendar: bool,
    /// Optional 1:1 prior-year day key column on the calendar table for
    /// partition-pruned retail/fiscal calendar shifts (ADR-0023).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub py_day_column: Option<String>,
}

impl Dimension {
    /// Physical table holding this dimension's attributes (`table` when
    /// explicitly set and non-empty, otherwise `fact_table` for degenerate
    /// dimensions).
    pub fn effective_table<'a>(&'a self, fact_table: &'a str) -> &'a str {
        self.table
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| fact_table.trim())
    }

    /// True when the dimension lives directly on the cube's fact table and
    /// requires no separate SQL join.
    pub fn is_degenerate(&self, fact_table: &str) -> bool {
        if self.bridge.is_some() {
            return false;
        }
        (self.join.is_none() && self.parent_dimension.is_none())
            || self.effective_table(fact_table) == fact_table.trim()
    }

    /// The levels of one hierarchy, or of the dimension's only hierarchy
    /// when `hierarchy` is `None` (v1 assumes one hierarchy per dimension).
    /// Ambiguous or unknown hierarchies yield `None` rather than a guess.
    pub fn levels(&self, hierarchy: Option<&str>) -> Option<&[Level]> {
        match hierarchy {
            Some(h) => self
                .hierarchies
                .iter()
                .find(|x| x.name == h)
                .map(|x| x.levels.as_slice()),
            None => match self.hierarchies.as_slice() {
                [only] => Some(only.levels.as_slice()),
                _ => None,
            },
        }
    }

    /// The caption of this dimension's `(All)` member (`All Products`,
    /// `All Times`). See [`all_member_caption`].
    pub fn all_member_name(&self) -> String {
        all_member_caption(&self.name)
    }

    /// The level *values* a member unique-name assigns, in level order.
    ///
    /// `[Store].[Store Country].[USA]` → `["USA"]`, `[Product].[Brand].[Brand
    /// A]` → `["Brand A"]`, and `[Product].[All Products]` → `[]`. The empty
    /// case is the important one: the `(All)` member assigns no level value, so
    /// it must lower to an unfiltered aggregate, not to a filter on a member
    /// literally named "All Products" (which matches no row and silently
    /// returns an empty cellset).
    ///
    /// Dimension name, hierarchy names, level names and the `(All)` member are
    /// all skipped; everything else fills the next level in sequence.
    pub fn member_values<'a>(&self, levels: &[Level], unique_name: &'a str) -> Vec<&'a str> {
        let all = self.all_member_name();
        unique_name
            .split('.')
            .map(|s| s.trim().trim_matches(|c| c == '[' || c == ']'))
            .filter(|s| !s.is_empty())
            .skip(1)
            .filter(|s| {
                *s != all
                    && *s != "(All)"
                    && !levels.iter().any(|l| l.name == *s)
                    && !self.hierarchies.iter().any(|h| h.name == *s)
            })
            .collect()
    }
}

/// A measure: plain (`column` + `aggregation`) or `calculated` (opaque
/// `expression` string — MDX expression parsing is Phase 2, not here).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Measure {
    pub name: String,
    #[serde(default)]
    pub column: Option<String>,
    #[serde(default)]
    pub aggregation: Option<Aggregation>,
    #[serde(default)]
    pub calculated: bool,
    #[serde(default)]
    pub expression: Option<String>,
    /// Excel/Mondrian number format for the measure's cells
    /// (`#,###`, `#,###.00`). Reported as `DEFAULT_FORMAT_STRING` by
    /// `MDSCHEMA_MEASURES` and applied to each cell's `FORMATTED_VALUE`,
    /// which is what a PivotTable actually displays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format_string: Option<String>,
    /// Optional SSAS/Excel display folder (`MEASURE_DISPLAY_FOLDER`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// Hide intermediate helper measures from PivotTable field lists while
    /// keeping them referenceable by calculated measures (`MEASURE_IS_VISIBLE`).
    #[serde(default)]
    pub hidden: bool,
    /// Period-over-period shift shorthand (e.g. `"-1 year"`, `"-1 quarter"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<String>,
    /// Explicit 1:1 prior-period key column for partition-pruned joins.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset_key: Option<String>,
    /// Dimensions or `Dimension.Level` qualifiers excluded from GROUP BY
    /// when computing denominators for `% of Parent` / `% of Total`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude_dimensions: Vec<String>,
    /// Semi-additive snapshot evaluation mode over the calendar dimension.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub semi_additive: Option<SemiAdditiveMode>,
    /// Optional intraday tie-breaker column (e.g. `event_ts` or `seq_id`) appended
    /// after the calendar ordering column in `DENSE_RANK() OVER (ORDER BY ...)`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub semi_additive_order_by: Option<String>,
}

/// Row-security rule of a role: restrict `dimension` by `predicate`.
/// The predicate is an opaque string in Phase 1 (validated AST lands in
/// Step 1.5); enforcement happens in Phase 2 at OLAP-IR injection
/// (ADR-0001), never here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RowSecurity {
    pub dimension: String,
    pub predicate: String,
}

/// A named role. `row_security: None` means unrestricted (admin-style);
/// Phase 1.5 adds default-deny semantics on top.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Role {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub row_security: Option<RowSecurity>,
}

/// A cube: fact table + grain + measures + dimensions + roles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cube {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    pub datasource: String,
    pub fact_table: String,
    /// Explicit grain: what one fact row represents (never inferred —
    /// see `docs/ARCHITECTURE.md` §3.4).
    pub grain: String,
    #[serde(default)]
    pub measures: Vec<Measure>,
    /// The measure a query that names none evaluates against — Mondrian's
    /// `defaultMeasure` cube attribute. Without it the resolver falls back to
    /// the first non-calculated measure, which is *not* what the oracle does:
    /// eMondrian's FoodMart declares Store Sales first and still defaults to
    /// Unit Sales, and every no-measure query (`04-functions/
    /// hierarchize-addcalculatedmembers.mdx`) compares against the wrong
    /// measure without this.
    #[serde(default)]
    pub default_measure: Option<String>,
    #[serde(default)]
    pub dimensions: Vec<Dimension>,
    #[serde(default)]
    pub roles: Vec<Role>,
    /// Emit ClickHouse `FINAL` modifier on `fact_table` scans (e.g.
    /// `ReplacingMergeTree` / `CollapsingMergeTree` deduplication).
    #[serde(default)]
    pub final_required: bool,
    /// Pre-aggregated tables / materialized views eligible for automatic query routing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aggregate_tables: Vec<AggregateTable>,
}

/// Top-level schema file shape: `cube:` mapping (one cube per file in
/// Phase 1; `SemanticModel` holds a `Vec` for the multi-cube future).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaFile {
    pub cube: Cube,
}

/// In-memory semantic model (Step 1.4 grows the query API on this type).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SemanticModel {
    pub cubes: Vec<Cube>,
}

impl SemanticModel {
    /// Load and validate one schema file (`schemas/examples/*.yaml` shape).
    pub fn load_file(path: impl AsRef<std::path::Path>) -> Result<Self, Error> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path).map_err(|source| Error::Io {
            path: path.display().to_string(),
            source,
        })?;
        Self::load_str(&text, &path.display().to_string())
    }

    /// Parse + validate schema text (used by `load_file` and tests).
    ///
    /// ```
    /// # use rolap_semantic::SemanticModel;
    /// let text = include_str!("../../../schemas/examples/sales_cube.yaml");
    /// let model = SemanticModel::load_str(text, "sales_cube.yaml").unwrap();
    /// let cube = model.cube("Sales").unwrap();
    /// assert_eq!(cube.measures().len(), 3);
    /// assert_eq!(cube.dimensions().len(), 2);
    /// ```
    pub fn load_str(text: &str, origin: &str) -> Result<Self, Error> {
        let file: SchemaFile = serde_yaml::from_str(text).map_err(|e| Error::Yaml {
            path: origin.to_string(),
            message: e.to_string(),
        })?;
        let errors = validate_cube(&file.cube);
        if errors.is_empty() {
            Ok(Self {
                cubes: vec![file.cube],
            })
        } else {
            Err(Error::Validation(errors))
        }
    }

    /// All cubes in the model.
    pub fn cubes(&self) -> &[Cube] {
        &self.cubes
    }

    /// Find a cube by name (what Phase 2's resolver calls for `FROM [Sales]`).
    pub fn cube(&self, name: &str) -> Option<&Cube> {
        self.cubes.iter().find(|c| c.name == name)
    }
}

impl Cube {
    /// All measures of this cube.
    pub fn measures(&self) -> &[Measure] {
        &self.measures
    }

    /// Find a measure by name (what the resolver calls for `[Measures].[X]`).
    pub fn measure(&self, name: &str) -> Option<&Measure> {
        self.measures.iter().find(|m| m.name == name)
    }

    /// The cube's default measure: the first aggregatable one.
    ///
    /// MDX evaluates a query that names no measure against the cube's default
    /// measure. Excel sends exactly that shape on a pivot-cache refresh
    /// (`DrilldownLevel({[Product].[All Products]})` ON COLUMNS, no measures on
    /// any axis), so a plan with no measure column renders an empty cellset and
    /// the pivot shows no values at all. SSAS/Mondrian both resolve this to the
    /// first measure the cube declares; a calculated one is skipped because it
    /// is derived and would make the default self-referential.
    pub fn default_measure(&self) -> Option<&Measure> {
        if let Some(name) = &self.default_measure {
            if let Some(found) = self.measures.iter().find(|m| &m.name == name) {
                return Some(found);
            }
        }
        self.measures
            .iter()
            .find(|m| !m.calculated)
            .or_else(|| self.measures.first())
    }

    /// All dimensions of this cube.
    pub fn dimensions(&self) -> &[Dimension] {
        &self.dimensions
    }

    /// Find a dimension by name.
    pub fn dimension(&self, name: &str) -> Option<&Dimension> {
        self.dimensions.iter().find(|d| d.name == name)
    }

    /// Find a hierarchy within a dimension.
    pub fn hierarchy(&self, dimension: &str, hierarchy: &str) -> Option<&Hierarchy> {
        self.dimension(dimension)?
            .hierarchies
            .iter()
            .find(|h| h.name == hierarchy)
    }

    /// Levels of a hierarchy (what member enumeration walks in Phase 3).
    pub fn levels(&self, dimension: &str, hierarchy: &str) -> Option<&[Level]> {
        self.hierarchy(dimension, hierarchy)
            .map(|h| h.levels.as_slice())
    }

    /// All roles defined on this cube.
    pub fn roles(&self) -> &[Role] {
        &self.roles
    }

    /// Find a role by name.
    pub fn role(&self, name: &str) -> Option<&Role> {
        self.roles.iter().find(|r| r.name == name)
    }

    /// Raw row-security predicate for a role, if it has one.
    ///
    /// Returns `None` both when the role is unknown and when it is
    /// unrestricted — use [`Cube::access`] when the distinction matters.
    /// The predicate is returned, never enforced, here: enforcement
    /// happens in Phase 2 at OLAP-IR injection (ADR-0001).
    pub fn row_predicate(&self, role: &str) -> Option<&str> {
        self.role(role)?
            .row_security
            .as_ref()
            .map(|rs| rs.predicate.as_str())
    }

    /// Resolve what `role` may see: [`rbac::Access::Unrestricted`],
    /// [`rbac::Access::Restricted`], or [`rbac::Access::Deny`]
    /// (default-deny for unknown roles and unparseable predicates).
    pub fn access(&self, role: &str) -> rbac::Access {
        rbac::access(self, role)
    }
}

/// Validate one cube. Returns every fired rule (additive — each rule has
/// its own unit coverage in `tests/loader.rs` fixtures).
pub fn validate_cube(cube: &Cube) -> Vec<ValidationError> {
    let mut errors = Vec::new();
    let at = |what: &str| format!("cube {} > {}", cube.name, what);

    if cube.datasource.trim().is_empty() {
        errors.push(ValidationError::new(
            "required-datasource",
            at("datasource"),
            "cube must declare a datasource",
        ));
    }
    if cube.fact_table.trim().is_empty() {
        errors.push(ValidationError::new(
            "required-fact-table",
            at("fact_table"),
            "cube must declare a fact table",
        ));
    }
    if cube.grain.trim().is_empty() {
        errors.push(ValidationError::new(
            "required-grain",
            at("grain"),
            "cube must declare an explicit grain (never inferred)",
        ));
    }

    // Unique names per scope.
    for (rule, names) in [
        (
            "unique-measure-names",
            cube.measures
                .iter()
                .map(|m| m.name.as_str())
                .collect::<Vec<_>>(),
        ),
        (
            "unique-dimension-names",
            cube.dimensions
                .iter()
                .map(|d| d.name.as_str())
                .collect::<Vec<_>>(),
        ),
        (
            "unique-role-names",
            cube.roles
                .iter()
                .map(|r| r.name.as_str())
                .collect::<Vec<_>>(),
        ),
    ] {
        let mut seen = std::collections::HashSet::new();
        for name in names {
            if !seen.insert(name) {
                errors.push(ValidationError::new(
                    rule,
                    at(&format!("duplicate name '{name}'")),
                    format!("names must be unique within their scope, got '{name}' twice"),
                ));
            }
        }
    }

    for m in &cube.measures {
        let where_ = at(&format!("measure '{}'", m.name));
        if m.calculated {
            if m.expression
                .as_ref()
                .map(|e| e.trim().is_empty())
                .unwrap_or(true)
            {
                errors.push(ValidationError::new(
                    "calculated-requires-expression",
                    where_.clone(),
                    "calculated measures must carry an expression (parsed in Phase 2)",
                ));
            }
            if m.column.is_some() || m.aggregation.is_some() {
                errors.push(ValidationError::new(
                    "calculated-no-column-or-aggregation",
                    where_,
                    "calculated measures must not declare column/aggregation",
                ));
            }
        } else {
            if m.column
                .as_ref()
                .map(|c| c.trim().is_empty())
                .unwrap_or(true)
            {
                errors.push(ValidationError::new(
                    "plain-requires-column",
                    where_.clone(),
                    "plain measures must declare a column",
                ));
            }
            if m.aggregation.is_none() {
                errors.push(ValidationError::new(
                    "plain-requires-aggregation",
                    where_.clone(),
                    "plain measures must declare an aggregation from the closed set",
                ));
            }
        }
        if let Some(off) = m.offset.as_deref() {
            if !is_valid_offset_expr(off) {
                errors.push(ValidationError::new(
                    "invalid-measure-offset",
                    where_.clone(),
                    format!(
                        "invalid offset '{off}': expected '<signed integer> year|quarter|month|week|day'"
                    ),
                ));
            }
        }
        for ex in &m.exclude_dimensions {
            let trimmed = ex.trim();
            let (dim_name, opt_lvl) = match trimmed.split_once('.') {
                Some((d, l)) => (d.trim(), Some(l.trim())),
                None => (trimmed, None),
            };
            match cube.dimension(dim_name) {
                None => {
                    errors.push(ValidationError::new(
                        "unknown-excluded-dimension",
                        where_.clone(),
                        format!(
                            "exclude_dimensions entry '{ex}' names no dimension on cube '{}'",
                            cube.name
                        ),
                    ));
                }
                Some(dim) => {
                    if let Some(lvl_name) = opt_lvl {
                        let has_level = dim
                            .hierarchies
                            .iter()
                            .flat_map(|h| h.levels.iter())
                            .any(|l| l.name == lvl_name);
                        if !has_level {
                            errors.push(ValidationError::new(
                                "unknown-excluded-dimension",
                                where_.clone(),
                                format!(
                                    "exclude_dimensions entry '{ex}' names no level '{lvl_name}' on dimension '{}'",
                                    dim.name
                                ),
                            ));
                        }
                    }
                }
            }
        }
        if m.semi_additive.is_some() && !cube_has_calendar_dimension(cube) {
            errors.push(ValidationError::new(
                "semi-additive-requires-calendar",
                where_.clone(),
                "semi_additive measures require a calendar/time dimension on the cube (set is_calendar: true or add a time_part level)",
            ));
        }
        if let Some(raw_tie) = m.semi_additive_order_by.as_deref() {
            let trimmed = raw_tie.trim();
            if trimmed.is_empty() || !is_safe_column_ident(trimmed) {
                errors.push(ValidationError::new(
                    "invalid-semi-additive-order-by",
                    where_.clone(),
                    format!(
                        "invalid semi_additive_order_by '{raw_tie}': expected a non-empty SQL column identifier ([A-Za-z0-9_.])"
                    ),
                ));
            }
            if m.semi_additive.is_none() {
                errors.push(ValidationError::new(
                    "semi-additive-order-by-requires-semi-additive",
                    where_,
                    "semi_additive_order_by can only be set on measures that also declare semi_additive",
                ));
            }
        }
    }

    for d in &cube.dimensions {
        let dw = at(&format!("dimension '{}'", d.name));
        if d.table.as_deref().is_some_and(|t| t.trim().is_empty()) {
            errors.push(ValidationError::new(
                "required-dim-table",
                dw.clone(),
                "dimension table cannot be blank when specified (omit `table` for degenerate dimensions)",
            ));
        }
        let dim_table = d.effective_table(&cube.fact_table);
        match (&d.join, &d.bridge) {
            (Some(j), _) => {
                if j.fact_column.trim().is_empty() || j.dim_column.trim().is_empty() {
                    errors.push(ValidationError::new(
                        "required-join-columns",
                        dw.clone(),
                        "join must declare fact_column and dim_column",
                    ));
                }
            }
            (None, Some(b)) => {
                if b.bridge_table.trim().is_empty()
                    || b.fact_column.trim().is_empty()
                    || b.bridge_fact_column.trim().is_empty()
                    || b.bridge_dim_column.trim().is_empty()
                    || b.dim_column.trim().is_empty()
                {
                    errors.push(ValidationError::new(
                        "invalid-bridge-join",
                        dw.clone(),
                        "bridge join must declare bridge_table, fact_column, bridge_fact_column, bridge_dim_column, and dim_column",
                    ));
                }
                if let Some(w) = b.weight_column.as_deref() {
                    let wt = w.trim();
                    if wt.is_empty() || !is_safe_column_ident(wt) {
                        errors.push(ValidationError::new(
                            "invalid-bridge-join",
                            dw.clone(),
                            format!("invalid bridge weight_column '{w}': expected safe SQL identifier"),
                        ));
                    }
                }
                if dim_table == cube.fact_table.trim() {
                    errors.push(ValidationError::new(
                        "invalid-bridge-join",
                        dw.clone(),
                        "bridge dimension must declare its own dimension table",
                    ));
                }
            }
            (None, None) => {
                if !dim_table.is_empty() && dim_table != cube.fact_table.trim() {
                    errors.push(ValidationError::new(
                        "required-join-columns",
                        dw.clone(),
                        format!(
                            "dimension on table '{}' differs from fact_table '{}' and must declare a join",
                            dim_table, cube.fact_table
                        ),
                    ));
                }
            }
        }
        if let Some(b) = &d.bridge {
            if d.join.is_some()
                && (b.bridge_table.trim().is_empty()
                    || b.fact_column.trim().is_empty()
                    || b.bridge_fact_column.trim().is_empty()
                    || b.bridge_dim_column.trim().is_empty()
                    || b.dim_column.trim().is_empty())
            {
                errors.push(ValidationError::new(
                    "invalid-bridge-join",
                    dw.clone(),
                    "bridge join must declare bridge_table, fact_column, bridge_fact_column, bridge_dim_column, and dim_column",
                ));
            }
        }
        if let Some(parent_name) = d.parent_dimension.as_deref() {
            let ptrimmed = parent_name.trim();
            if ptrimmed.is_empty() || cube.dimension(ptrimmed).is_none() {
                errors.push(ValidationError::new(
                    "unknown-parent-dimension",
                    dw.clone(),
                    format!(
                        "parent_dimension '{parent_name}' names no dimension on cube '{}'",
                        cube.name
                    ),
                ));
            } else {
                // Detect cycles in parent_dimension chain.
                let mut visited = std::collections::HashSet::new();
                visited.insert(d.name.as_str());
                let mut cursor = Some(ptrimmed);
                while let Some(cur_name) = cursor {
                    if !visited.insert(cur_name) {
                        errors.push(ValidationError::new(
                            "cyclic-parent-dimension",
                            dw.clone(),
                            format!(
                                "dimension '{}' has cyclic parent_dimension chain through '{cur_name}'",
                                d.name
                            ),
                        ));
                        break;
                    }
                    cursor = cube
                        .dimension(cur_name)
                        .and_then(|pd| pd.parent_dimension.as_deref())
                        .map(str::trim);
                }
            }
        }
        let mut seen_h = std::collections::HashSet::new();
        for h in &d.hierarchies {
            if !seen_h.insert(h.name.as_str()) {
                errors.push(ValidationError::new(
                    "unique-hierarchy-names",
                    format!("{dw} > hierarchy '{}'", h.name),
                    "hierarchy names must be unique within a dimension",
                ));
            }
            let mut seen_l = std::collections::HashSet::new();
            for l in &h.levels {
                if !seen_l.insert(l.name.as_str()) {
                    errors.push(ValidationError::new(
                        "unique-level-names",
                        format!("{dw} > hierarchy '{}' > level '{}'", h.name, l.name),
                        "level names must be unique within a hierarchy",
                    ));
                }
                if l.column.trim().is_empty() {
                    errors.push(ValidationError::new(
                        "required-level-column",
                        format!("{dw} > hierarchy '{}' > level '{}'", h.name, l.name),
                        "levels must declare a column",
                    ));
                }
            }
        }
    }

    for r in &cube.roles {
        if let Some(rs) = &r.row_security {
            let dim_exists = cube.dimensions.iter().any(|d| d.name == rs.dimension);
            if !dim_exists {
                errors.push(ValidationError::new(
                    "role-dimension-exists",
                    at(&format!("role '{}'", r.name)),
                    format!(
                        "row_security.dimension '{}' names no dimension of this cube",
                        rs.dimension
                    ),
                ));
            }
            if rs.predicate.trim().is_empty() {
                errors.push(ValidationError::new(
                    "role-predicate-required",
                    at(&format!("role '{}'", r.name)),
                    "row_security rules must carry a predicate (fail-safe: never silent unfiltered)",
                ));
            } else if dim_exists {
                // Grammar + attribute scope (Step 1.5). Skipped when the
                // dimension itself is unknown to avoid double-reporting.
                errors.extend(rbac::validate_predicate(
                    cube,
                    &r.name,
                    &rs.dimension,
                    &rs.predicate,
                ));
            }
        }
    }

    for agg in &cube.aggregate_tables {
        let aw = at(&format!("aggregate_table '{}'", agg.name));
        if agg.name.trim().is_empty() || agg.table.trim().is_empty() {
            errors.push(ValidationError::new(
                "invalid-aggregate-table",
                aw.clone(),
                "aggregate_table must declare non-empty name and table",
            ));
        }
        for g in &agg.grain_dimensions {
            let trimmed = g.trim();
            let (dim_name, opt_lvl) = match trimmed.split_once('.') {
                Some((d, l)) => (d.trim(), Some(l.trim())),
                None => (trimmed, None),
            };
            match cube.dimension(dim_name) {
                None => errors.push(ValidationError::new(
                    "invalid-aggregate-table",
                    aw.clone(),
                    format!("grain_dimensions entry '{g}' names no dimension on cube '{}'", cube.name),
                )),
                Some(dim) => {
                    if let Some(lvl) = opt_lvl {
                        let has_level = dim
                            .hierarchies
                            .iter()
                            .flat_map(|h| h.levels.iter())
                            .any(|l| l.name == lvl);
                        if !has_level {
                            errors.push(ValidationError::new(
                                "invalid-aggregate-table",
                                aw.clone(),
                                format!(
                                    "grain_dimensions entry '{g}' names no level '{lvl}' on dimension '{}'",
                                    dim.name
                                ),
                            ));
                        }
                    }
                }
            }
        }
        for m_name in &agg.measures {
            if cube.measure(m_name.trim()).is_none() {
                errors.push(ValidationError::new(
                    "invalid-aggregate-table",
                    aw.clone(),
                    format!("aggregate_table measure '{m_name}' names no measure on cube '{}'", cube.name),
                ));
            }
        }
    }

    errors
}

fn is_valid_offset_expr(raw: &str) -> bool {
    let parts: Vec<&str> = raw.split_whitespace().collect();
    if parts.len() != 2 {
        return false;
    }
    if parts[0].parse::<i32>().is_err() {
        return false;
    }
    matches!(
        parts[1].to_ascii_lowercase().as_str(),
        "year"
            | "years"
            | "quarter"
            | "quarters"
            | "month"
            | "months"
            | "week"
            | "weeks"
            | "day"
            | "days"
    )
}

fn cube_has_calendar_dimension(cube: &Cube) -> bool {
    cube.dimensions.iter().any(|d| {
        d.is_calendar
            || d.hierarchies
                .iter()
                .flat_map(|h| h.levels.iter())
                .any(|l| l.time_part.is_some())
            || d.name.to_ascii_lowercase().contains("time")
            || d.name.to_ascii_lowercase().contains("date")
    })
}

fn is_safe_column_ident(raw: &str) -> bool {
    !raw.is_empty()
        && raw.split('.').all(|seg| {
            !seg.is_empty()
                && seg
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example_cube() -> Cube {
        Cube {
            name: "Sales".to_string(),
            catalog: None,
            description: Some("Order-line-level sales facts.".to_string()),
            datasource: "clickhouse_prod".to_string(),
            fact_table: "sales.fact_order_lines".to_string(),
            grain: "one row per order line".to_string(),
            default_measure: None,
            measures: vec![
                Measure {
                    name: "Sales Amount".to_string(),
                    column: Some("net_amount".to_string()),
                    aggregation: Some(Aggregation::Sum),
                    calculated: false,
                    expression: None,
                    format_string: None,
                    folder: None,
                    hidden: false,
                    offset: None,
                    offset_key: None,
                    exclude_dimensions: Vec::new(),
                    semi_additive: None,
                    semi_additive_order_by: None,
                },
                Measure {
                    name: "Average Order Value".to_string(),
                    column: None,
                    aggregation: None,
                    calculated: true,
                    format_string: None,
                    expression: Some(
                        "[Measures].[Sales Amount] / [Measures].[Order Count]".to_string(),
                    ),
                    folder: None,
                    hidden: false,
                    offset: None,
                    offset_key: None,
                    exclude_dimensions: Vec::new(),
                    semi_additive: None,
                    semi_additive_order_by: None,
                },
            ],
            dimensions: vec![Dimension {
                name: "Product".to_string(),
                table: Some("sales.dim_product".to_string()),
                datasource: None,
                join: Some(Join {
                    fact_column: "product_id".to_string(),
                    dim_column: "id".to_string(),
                    relationship: Relationship::ManyToOne,
                }),
                hierarchies: vec![Hierarchy {
                    name: "Product".to_string(),
                    levels: vec![
                        Level {
                            name: "Category".to_string(),
                            column: "category".to_string(),
                            time_part: None,
                        },
                        Level {
                            name: "Product Name".to_string(),
                            column: "name".to_string(),
                            time_part: None,
                        },
                    ],
                }],
                parent_dimension: None,
                bridge: None,
                is_calendar: false,
                py_day_column: None,
            }],
            roles: vec![Role {
                name: "RegionalManager".to_string(),
                description: Some("Can only see their own region's sales.".to_string()),
                row_security: Some(RowSecurity {
                    dimension: "Product".to_string(),
                    predicate: "true".to_string(),
                }),
            }],
            final_required: false,
            aggregate_tables: Vec::new(),
        }
    }

    #[test]
    fn model_types_hold_example_shape() {
        let cube = example_cube();
        assert_eq!(cube.name, "Sales");
        assert_eq!(cube.measures.len(), 2);
        assert!(cube.measures[1].calculated);
        assert_eq!(
            cube.dimensions[0].join.as_ref().unwrap().relationship,
            Relationship::ManyToOne
        );
        assert_eq!(cube.dimensions[0].hierarchies[0].levels.len(), 2);
        assert_eq!(cube.roles[0].name, "RegionalManager");
    }

    #[test]
    fn aggregation_deserializes_closed_set() {
        assert_eq!(
            serde_yaml::from_str::<Aggregation>("sum").unwrap(),
            Aggregation::Sum
        );
        assert_eq!(
            serde_yaml::from_str::<Aggregation>("count_distinct").unwrap(),
            Aggregation::CountDistinct
        );
        assert!(serde_yaml::from_str::<Aggregation>("median").is_err());
    }

    #[test]
    fn relationship_deserializes_closed_set() {
        assert_eq!(
            serde_yaml::from_str::<Relationship>("many_to_one").unwrap(),
            Relationship::ManyToOne
        );
        assert!(serde_yaml::from_str::<Relationship>("many_to_many").is_err());
    }

    #[test]
    fn measure_yaml_round_trip() {
        let yaml = "name: Sales Amount\ncolumn: net_amount\naggregation: sum\n";
        let m: Measure = serde_yaml::from_str(yaml).unwrap();
        assert!(!m.calculated);
        assert_eq!(m.aggregation, Some(Aggregation::Sum));
        let back = serde_yaml::to_string(&m).unwrap();
        let again: Measure = serde_yaml::from_str(&back).unwrap();
        assert_eq!(m, again);
    }

    #[test]
    fn role_without_row_security_is_unrestricted() {
        let role: Role = serde_yaml::from_str("name: Admin\n").unwrap();
        assert!(role.row_security.is_none());
    }

    fn loaded_example() -> SemanticModel {
        let text = include_str!("../../../schemas/examples/sales_cube.yaml");
        SemanticModel::load_str(text, "sales_cube.yaml").unwrap()
    }

    #[test]
    fn api_finds_cube_measure_dimension_levels() {
        let model = loaded_example();
        let cube = model.cube("Sales").expect("Sales cube");
        assert!(model.cube("Nope").is_none());
        let m = cube.measure("Sales Amount").expect("measure");
        assert_eq!(m.aggregation, Some(Aggregation::Sum));
        assert!(cube.measure("Nope").is_none());
        let levels = cube.levels("Time", "Calendar").expect("levels");
        assert_eq!(levels.len(), 4);
        assert_eq!(levels[0].name, "Year");
        assert!(cube.levels("Time", "Nope").is_none());
        assert!(cube.levels("Nope", "Calendar").is_none());
    }

    #[test]
    fn api_returns_row_predicate() {
        let model = loaded_example();
        let cube = model.cube("Sales").unwrap();
        assert_eq!(cube.row_predicate("RegionalManager"), Some("true"));
        assert_eq!(cube.row_predicate("Nobody"), None);
    }

    #[test]
    fn all_member_caption_is_the_plural_the_oracle_uses() {
        // `MDSCHEMA_MEMBERS` advertises `All Products` / `All Times`, so MDX
        // `[Product].[All Products]` has to resolve against the same name the
        // member rowset publishes.
        assert_eq!(all_member_caption("Product"), "All Products");
        assert_eq!(all_member_caption("Time"), "All Times");
        let dim = &example_cube().dimensions[0];
        assert_eq!(dim.all_member_name(), "All Products");
    }

    #[test]
    fn levels_accepts_an_explicit_or_the_only_hierarchy() {
        let dim = &example_cube().dimensions[0];
        let explicit = dim.levels(Some("Product")).expect("named hierarchy");
        assert_eq!(explicit.len(), 2);
        let implicit = dim.levels(None).expect("only hierarchy");
        assert_eq!(implicit, explicit);
        assert!(dim.levels(Some("Nope")).is_none());

        let mut ambiguous = dim.clone();
        ambiguous.hierarchies.push(Hierarchy {
            name: "Other".to_string(),
            levels: vec![],
        });
        assert!(
            ambiguous.levels(None).is_none(),
            "two hierarchies with no qualifier must not guess"
        );
    }

    #[test]
    fn member_values_maps_a_unique_name_onto_level_values() {
        let dim = &example_cube().dimensions[0];
        let levels = dim.levels(None).unwrap();
        // The `(All)` member assigns no level value: lowering it to a filter
        // on a member literally named "All Products" matches no row, which is
        // how every Excel pivot-cache refresh returned an empty cellset.
        assert!(dim
            .member_values(levels, "[Product].[All Products]")
            .is_empty());
        assert!(dim.member_values(levels, "[Product].[(All)]").is_empty());
        // Hierarchy and level segments are skipped; only values remain.
        assert_eq!(
            dim.member_values(levels, "[Product].[Category].[Beverages]"),
            vec!["Beverages"]
        );
        assert_eq!(
            dim.member_values(levels, "[Product].[Beverages].[Cola]"),
            vec!["Beverages", "Cola"]
        );
    }

    #[test]
    fn starrocks_and_iceberg_cube_templates_validate_with_degenerate_and_date_levels() {
        let sr = include_str!("../../../templates/connections/starrocks_cube.yaml");
        let sr_model = SemanticModel::load_str(sr, "starrocks_cube.yaml")
            .expect("starrocks_cube.yaml template must validate");
        let sr_cube = sr_model.cube("StarRocksSales").unwrap();
        let order_date = sr_cube.dimension("Order Date").unwrap();
        assert!(order_date.is_degenerate(&sr_cube.fact_table));
        assert_eq!(order_date.effective_table(&sr_cube.fact_table), "rolap_sales.orders");
        assert_eq!(
            order_date.hierarchies[0].levels[0].time_part,
            Some(TimePart::Year)
        );

        let ice = include_str!("../../../templates/connections/iceberg_cube.yaml");
        let ice_model = SemanticModel::load_str(ice, "iceberg_cube.yaml")
            .expect("iceberg_cube.yaml template must validate");
        let ice_cube = ice_model.cube("IcebergLakehouseSales").unwrap();
        assert!(ice_cube
            .dimension("Order Info")
            .unwrap()
            .is_degenerate(&ice_cube.fact_table));
    }

    #[test]
    fn shorthand_measures_and_calendar_fields_validate_and_round_trip() {
        let yaml = r#"
cube:
  name: InventoryAndSales
  datasource: clickhouse_prod
  fact_table: analytics.fact_daily
  grain: one row per store product day
  measures:
    - name: Sales LY
      column: net_sales
      aggregation: sum
      folder: Time Intelligence
      offset: "-1 year"
      offset_key: py_day_id
    - name: Category Total
      column: net_sales
      aggregation: sum
      hidden: true
      exclude_dimensions:
        - Product.Product Name
    - name: Closing Stock
      column: on_hand_qty
      aggregation: sum
      folder: Inventory
      semi_additive: last_non_empty
  dimensions:
    - name: Calendar
      is_calendar: true
      py_day_column: py_day_id
      hierarchies:
        - name: Calendar
          levels:
            - name: Day
              column: order_date
              time_part: day
    - name: Product
      table: analytics.dim_product
      join:
        fact_column: product_id
        dim_column: id
        relationship: many_to_one
      hierarchies:
        - name: Product
          levels:
            - name: Category
              column: category
            - name: Product Name
              column: name
"#;
        let model = SemanticModel::load_str(yaml, "shorthand.yaml").expect("valid shorthands");
        let cube = model.cube("InventoryAndSales").unwrap();
        let ly = cube.measure("Sales LY").unwrap();
        assert_eq!(ly.folder.as_deref(), Some("Time Intelligence"));
        assert_eq!(ly.offset.as_deref(), Some("-1 year"));
        assert_eq!(ly.offset_key.as_deref(), Some("py_day_id"));
        let cat_total = cube.measure("Category Total").unwrap();
        assert!(cat_total.hidden);
        assert_eq!(cat_total.exclude_dimensions, vec!["Product.Product Name"]);
        let stock = cube.measure("Closing Stock").unwrap();
        assert_eq!(stock.semi_additive, Some(SemiAdditiveMode::LastNonEmpty));
        let cal = cube.dimension("Calendar").unwrap();
        assert!(cal.is_calendar);
        assert_eq!(cal.py_day_column.as_deref(), Some("py_day_id"));
    }

    #[test]
    fn shorthand_validation_rejects_bad_offset_excluded_dim_and_missing_calendar() {
        let mut cube = example_cube();
        cube.measures[0].offset = Some("last year please".to_string());
        cube.measures[0].exclude_dimensions = vec!["MissingDim".to_string()];
        cube.measures[0].semi_additive = Some(SemiAdditiveMode::LastPeriodDay);
        cube.measures[0].semi_additive_order_by = Some("bad ident; DROP".to_string());
        let errs = validate_cube(&cube);
        let rules: Vec<&str> = errs.iter().map(|e| e.rule).collect();
        assert!(rules.contains(&"invalid-measure-offset"), "{rules:?}");
        assert!(rules.contains(&"unknown-excluded-dimension"), "{rules:?}");
        assert!(rules.contains(&"semi-additive-requires-calendar"), "{rules:?}");
        assert!(rules.contains(&"invalid-semi-additive-order-by"), "{rules:?}");

        let mut plain = example_cube();
        plain.measures[0].semi_additive_order_by = Some("snapshot_ts".to_string());
        let errs2 = validate_cube(&plain);
        assert!(
            errs2
                .iter()
                .any(|e| e.rule == "semi-additive-order-by-requires-semi-additive"),
            "{errs2:?}"
        );
    }

    #[test]
    fn snowflake_bridge_final_and_aggregate_tables_validate() {
        let yaml = r#"
cube:
  name: EnterpriseSales
  datasource: clickhouse_prod
  fact_table: dw.fact_orders
  grain: order line
  final_required: true
  measures:
    - name: Net Revenue
      column: net_revenue
      aggregation: sum
  dimensions:
    - name: Category
      table: dw.dim_category
      join:
        fact_column: category_id
        dim_column: id
        relationship: many_to_one
      hierarchies:
        - name: Category
          levels:
            - name: Category Name
              column: category_name
    - name: SubCategory
      table: dw.dim_subcategory
      parent_dimension: Category
      join:
        fact_column: category_id
        dim_column: id
        relationship: many_to_one
      hierarchies:
        - name: SubCategory
          levels:
            - name: SubCategory Name
              column: subcategory_name
    - name: Segment
      table: dw.dim_segment
      bridge:
        bridge_table: dw.bridge_order_segment
        fact_column: order_id
        bridge_fact_column: order_id
        bridge_dim_column: segment_id
        dim_column: id
        weight_column: alloc_weight
      hierarchies:
        - name: Segment
          levels:
            - name: Segment Name
              column: segment_name
  aggregate_tables:
    - name: mv_monthly_category
      table: dw.mv_category_sales
      grain_dimensions:
        - Category.Category Name
      measures:
        - Net Revenue
"#;
        let model = SemanticModel::load_str(yaml, "enterprise.yaml").expect("valid enterprise cube");
        let cube = model.cube("EnterpriseSales").unwrap();
        assert!(cube.final_required);
        assert_eq!(cube.aggregate_tables.len(), 1);
        assert_eq!(
            cube.dimension("SubCategory")
                .unwrap()
                .parent_dimension
                .as_deref(),
            Some("Category")
        );
        assert!(!cube
            .dimension("Segment")
            .unwrap()
            .is_degenerate(&cube.fact_table));

        // Cycle detection for parent_dimension + unknown MV measure
        let mut bad = cube.clone();
        bad.dimensions[0].parent_dimension = Some("SubCategory".to_string());
        bad.aggregate_tables[0].measures.push("Missing".to_string());
        let errs = validate_cube(&bad);
        let rules: Vec<&str> = errs.iter().map(|e| e.rule).collect();
        assert!(rules.contains(&"cyclic-parent-dimension"), "{rules:?}");
        assert!(rules.contains(&"invalid-aggregate-table"), "{rules:?}");
    }
}
