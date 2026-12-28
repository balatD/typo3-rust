//! `Query\Restriction`: constraints added to every SELECT for the queried tables.

use typo3_core::Tca;

use crate::Error;
use crate::expression::ExpressionBuilder;

/// `VersionState::MOVE_POINTER` / `DELETE_PLACEHOLDER`.
const MOVE_POINTER: i64 = 4;
const DELETE_PLACEHOLDER: i64 = 2;

#[derive(Debug, Clone, PartialEq)]
pub enum Restriction {
    Deleted,
    Hidden,
    StartTime {
        access_time: i64,
    },
    EndTime {
        access_time: i64,
    },
    FrontendGroup {
        group_ids: Vec<i64>,
    },
    Workspace {
        workspace_id: i64,
        include_all_versioned_records: bool,
    },
    /// `RootLevelRestriction`: only records on the root level (pid 0) of the given table
    /// aliases, of all tables if none are given.
    RootLevel {
        table_names: Vec<String>,
    },
    /// `PageIdListRestriction`: only records on the given pages.
    PageIdList {
        table_names: Vec<String>,
        page_ids: Vec<i64>,
    },
    /// `DocumentTypeExclusionRestriction`: no pages of the given doktypes.
    DocumentTypeExclusion {
        doktypes: Vec<i64>,
    },
}

impl Restriction {
    fn build(
        &self,
        alias: &str,
        table: &str,
        tca: &Tca,
        expression: &ExpressionBuilder,
    ) -> Result<String, Error> {
        let field = |name: &str| format!("{alias}.{name}");
        let applies_to_alias = |table_names: &[String]| {
            table_names.is_empty() || table_names.iter().any(|t| t == alias)
        };
        Ok(match self {
            Restriction::RootLevel { table_names } => {
                if applies_to_alias(table_names) {
                    expression.eq(&field("pid"), 0)
                } else {
                    String::new()
                }
            }
            Restriction::PageIdList {
                table_names,
                page_ids,
            } => {
                if !applies_to_alias(table_names) {
                    return Ok(String::new());
                }
                if page_ids.is_empty() {
                    return Err(Error::new(
                        1701857902,
                        "ExpressionBuilder::in() can not be used with an empty array value.",
                    ));
                }
                expression.in_list(&field("pid"), &to_sql(page_ids))
            }
            Restriction::DocumentTypeExclusion { doktypes } => {
                if table != "pages" {
                    return Ok(String::new());
                }
                if doktypes.is_empty() {
                    return Err(Error::new(
                        1701857904,
                        "ExpressionBuilder::notIn() can not be used with an empty array value.",
                    ));
                }
                expression.not_in_list(&field("doktype"), &to_sql(doktypes))
            }
            _ if !tca.has(table) => String::new(),
            Restriction::Deleted => tca
                .soft_delete_field(table)
                .map(|f| expression.eq(&field(&f), 0))
                .unwrap_or_default(),
            Restriction::Hidden => tca
                .disabled_field(table)
                .map(|f| expression.eq(&field(&f), 0))
                .unwrap_or_default(),
            Restriction::StartTime { access_time } => match tca.start_time_field(table) {
                Some(f) => {
                    require_access_time(*access_time)?;
                    expression.lte(&field(&f), access_time)
                }
                None => String::new(),
            },
            Restriction::EndTime { access_time } => match tca.end_time_field(table) {
                Some(f) => {
                    require_access_time(*access_time)?;
                    let f = field(&f);
                    expression.or(vec![expression.eq(&f, 0), expression.gt(&f, access_time)])
                }
                None => String::new(),
            },
            Restriction::FrontendGroup { group_ids } => match tca.user_group_field(table) {
                Some(f) => {
                    let f = field(&f);
                    let mut constraints = vec![
                        expression.is_null(&f),
                        expression.eq(&f, expression.literal("")),
                        expression.eq(&f, expression.literal("0")),
                    ];
                    for id in group_ids {
                        constraints
                            .push(expression.in_set(&f, &expression.literal(&id.to_string()))?);
                    }
                    expression.or(constraints)
                }
                None => String::new(),
            },
            Restriction::Workspace {
                workspace_id,
                include_all_versioned_records,
            } => {
                if !tca.is_workspace_aware(table) {
                    return Ok(String::new());
                }
                let workspace = if *workspace_id == 0 {
                    expression.eq(&field("t3ver_wsid"), 0)
                } else {
                    expression.in_list(
                        &field("t3ver_wsid"),
                        &["0".into(), workspace_id.to_string()],
                    )
                };
                if *include_all_versioned_records {
                    expression.and(vec![
                        workspace,
                        expression.neq(&field("t3ver_state"), DELETE_PLACEHOLDER),
                    ])
                } else {
                    expression.and(vec![
                        workspace,
                        expression.or(vec![
                            expression.eq(&field("t3ver_oid"), 0),
                            expression.eq(&field("t3ver_state"), MOVE_POINTER),
                        ]),
                    ])
                }
            }
        })
    }

    fn kind(&self) -> std::mem::Discriminant<Self> {
        std::mem::discriminant(self)
    }
}

fn to_sql(values: &[i64]) -> Vec<String> {
    values.iter().map(i64::to_string).collect()
}

fn require_access_time(access_time: i64) -> Result<(), Error> {
    if access_time == 0 {
        return Err(Error::new(
            1462820645,
            "accessTimeStamp needs to be set to an integer value, but is empty! Maybe $GLOBALS['SIM_ACCESS_TIME'] has been overridden somewhere?",
        ));
    }
    Ok(())
}

/// The visibility aspect the frontend container consults per table.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Visibility {
    pub include_hidden_pages: bool,
    pub include_hidden_content: bool,
    pub include_scheduled_records: bool,
}

/// A restriction container. `visibility` is set for `FrontendRestrictionContainer`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Restrictions {
    pub restrictions: Vec<Restriction>,
    pub visibility: Option<Visibility>,
}

impl Restrictions {
    /// `DefaultRestrictionContainer`.
    pub fn default_container(access_time: i64) -> Self {
        Self {
            restrictions: vec![
                Restriction::Deleted,
                Restriction::Hidden,
                Restriction::StartTime { access_time },
                Restriction::EndTime { access_time },
            ],
            visibility: None,
        }
    }

    /// `FrontendRestrictionContainer`.
    pub fn frontend_container(
        access_time: i64,
        workspace_id: i64,
        group_ids: Vec<i64>,
        visibility: Visibility,
    ) -> Self {
        Self {
            restrictions: vec![
                Restriction::Deleted,
                Restriction::Workspace {
                    workspace_id,
                    include_all_versioned_records: false,
                },
                Restriction::Hidden,
                Restriction::StartTime { access_time },
                Restriction::EndTime { access_time },
                Restriction::FrontendGroup { group_ids },
            ],
            visibility: Some(visibility),
        }
    }

    /// `add()`: replaces a restriction of the same type in place, otherwise appends.
    pub fn add(&mut self, restriction: Restriction) -> &mut Self {
        match self
            .restrictions
            .iter_mut()
            .find(|r| r.kind() == restriction.kind())
        {
            Some(existing) => *existing = restriction,
            None => self.restrictions.push(restriction),
        }
        self
    }

    /// `removeByType()`.
    pub fn remove(&mut self, restriction: &Restriction) -> &mut Self {
        self.restrictions.retain(|r| r.kind() != restriction.kind());
        self
    }

    pub fn remove_all(&mut self) -> &mut Self {
        self.restrictions.clear();
        self
    }

    pub(crate) fn build(
        &self,
        tables: &[(String, String)],
        tca: &Tca,
        expression: &ExpressionBuilder,
    ) -> Result<String, Error> {
        let mut constraints = Vec::new();
        match self.visibility {
            None => {
                for restriction in &self.restrictions {
                    let mut parts = Vec::new();
                    for (alias, table) in tables {
                        parts.push(restriction.build(alias, table, tca, expression)?);
                    }
                    constraints.push(expression.and(parts));
                }
            }
            Some(visibility) => {
                for restriction in &self.restrictions {
                    for (alias, table) in tables {
                        let disabled = match restriction {
                            Restriction::Hidden if table == "pages" => {
                                visibility.include_hidden_pages
                            }
                            Restriction::Hidden => visibility.include_hidden_content,
                            Restriction::StartTime { .. } | Restriction::EndTime { .. } => {
                                visibility.include_scheduled_records
                            }
                            _ => false,
                        };
                        if !disabled {
                            constraints.push(restriction.build(alias, table, tca, expression)?);
                        }
                    }
                }
            }
        }
        Ok(expression.and(constraints))
    }
}
