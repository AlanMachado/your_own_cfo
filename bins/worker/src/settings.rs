//! Reads and changes the settings accountants choose for an office or a company (RN-14).

use anyhow::{Context, bail};
use db::PgPool;
use db::companies::Company;
use db::settings::{SettingsChange, SettingsScope};
use engine::{ResolvedSettings, SettingsOverride};

pub fn office_scope(company: &Company) -> SettingsScope {
    SettingsScope {
        office_id: company.office_id,
        company_id: None,
    }
}

pub fn company_scope(company: &Company) -> SettingsScope {
    SettingsScope {
        office_id: company.office_id,
        company_id: Some(company.id),
    }
}

async fn read(
    conn: &mut db::PgConnection,
    scope: SettingsScope,
) -> anyhow::Result<SettingsOverride> {
    match db::settings::current(conn, scope).await? {
        Some(json) => serde_json::from_value(json)
            .with_context(|| format!("stored settings of {scope:?} are not valid")),
        None => Ok(SettingsOverride::default()),
    }
}

/// What was chosen for exactly this scope, without inheritance.
pub async fn chosen(pool: &PgPool, scope: SettingsScope) -> anyhow::Result<SettingsOverride> {
    let mut conn = pool.acquire().await?;
    read(&mut conn, scope).await
}

/// The settings a company ends up with, and which layer defined each one.
pub async fn effective(pool: &PgPool, company: &Company) -> anyhow::Result<ResolvedSettings> {
    let office = chosen(pool, office_scope(company)).await?;
    let own = chosen(pool, company_scope(company)).await?;
    Ok(ResolvedSettings::resolve(&office, &own))
}

/// Applies `edit` to the settings of a scope and records a new version with who changed it
/// and why. Returns `None`, recording nothing, when the edit changes nothing.
pub async fn change(
    pool: &PgPool,
    scope: SettingsScope,
    changed_by: &str,
    reason: &str,
    edit: impl FnOnce(&mut SettingsOverride),
) -> anyhow::Result<Option<SettingsOverride>> {
    if changed_by.trim().is_empty() || reason.trim().is_empty() {
        bail!("a settings change needs who made it and the reason");
    }
    let mut tx = pool.begin().await?;
    db::settings::lock_office(&mut tx, scope.office_id).await?;
    let before = read(&mut tx, scope).await?;
    let mut after = before.clone();
    edit(&mut after);
    if after == before {
        return Ok(None);
    }
    after.validate()?;
    db::settings::append(
        &mut tx,
        scope,
        &serde_json::to_value(&after)?,
        changed_by.trim(),
        reason.trim(),
    )
    .await?;
    tx.commit().await?;
    Ok(Some(after))
}

/// Every version of this scope's settings, latest first.
pub async fn history(pool: &PgPool, scope: SettingsScope) -> anyhow::Result<Vec<SettingsChange>> {
    Ok(db::settings::history(pool, scope).await?)
}
