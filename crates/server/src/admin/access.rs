//! Who is logged in, as which account, and what that account may see.
//!
//! Rules from Revive's `OA_Permission`: a user works as one account at a time. A manager reaches
//! everything below it, an advertiser or website only itself. Users of the administrator account
//! can switch to any account and have every permission there.

use std::ops::Deref;
use std::sync::Arc;

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use reoxide_entity::enums::{AccountKind, Permission};
use reoxide_entity::{
    account, account_user, advertiser, banner, campaign, manager, rule_set, tracker, user, website,
    zone,
};
use sea_orm::{ColumnTrait, ConnectionTrait, DbErr, EntityTrait, PaginatorTrait, QueryFilter};

use super::error::Error;
use super::session;
use crate::app::App;

pub struct Actor {
    pub user: user::Model,
    /// Whether the user belongs to the administrator account, whatever it works as now.
    pub is_admin: bool,
    pub account: account::Model,
    pub scope: Scope,
    pub permissions: Vec<Permission>,
    pub session: session::Handle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Admin,
    Manager { id: i64 },
    Advertiser { id: i64, manager_id: i64 },
    Website { id: i64, manager_id: i64 },
}

/// The accounts an object belongs to.
#[derive(Debug, Clone, Copy)]
pub struct Owner {
    pub manager_id: i64,
    pub manager_account: i64,
    pub advertiser_account: Option<i64>,
    pub website_account: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct Owned<M> {
    pub row: M,
    pub owner: Owner,
}

impl<M> Deref for Owned<M> {
    type Target = M;

    fn deref(&self) -> &M {
        &self.row
    }
}

/// Accounts of one kind only can be denied a permission. The others always have it.
fn concerns(permission: Permission, kind: AccountKind) -> bool {
    use Permission::*;
    match permission {
        BannerActivate | BannerDeactivate | BannerAdd | BannerEdit => {
            kind == AccountKind::Advertiser
        }
        ZoneAdd | ZoneDelete | ZoneEdit | ZoneInvocation | ZoneLink => kind == AccountKind::Website,
        SuperAccount => kind != AccountKind::Admin,
        UserLogAccess => matches!(kind, AccountKind::Advertiser | AccountKind::Website),
        ManagerDelete => kind == AccountKind::Manager,
    }
}

/// What can be granted to the users of an account.
pub fn grantable(kind: AccountKind) -> Vec<Permission> {
    use sea_orm::Iterable;
    // Revive has the permission to add banners, but no page where an advertiser could do so.
    Permission::iter()
        .filter(|permission| concerns(*permission, kind) && *permission != Permission::BannerAdd)
        .collect()
}

pub async fn is_admin(db: &impl ConnectionTrait, user_id: i64) -> Result<bool, DbErr> {
    let links = account_user::Entity::find()
        .filter(account_user::Column::UserId.eq(user_id))
        .inner_join(account::Entity)
        .filter(account::Column::Kind.eq(AccountKind::Admin));
    Ok(links.count(db).await? > 0)
}

impl Scope {
    pub async fn of(db: &impl ConnectionTrait, account: &account::Model) -> Result<Self, Error> {
        Ok(match account.kind {
            AccountKind::Admin => Self::Admin,
            AccountKind::Manager => {
                let row = manager::Entity::find()
                    .filter(manager::Column::AccountId.eq(account.id))
                    .one(db)
                    .await?
                    .ok_or(Error::NotFound)?;
                Self::Manager { id: row.id }
            }
            AccountKind::Advertiser => {
                let row = advertiser::Entity::find()
                    .filter(advertiser::Column::AccountId.eq(account.id))
                    .one(db)
                    .await?
                    .ok_or(Error::NotFound)?;
                Self::Advertiser { id: row.id, manager_id: row.manager_id }
            }
            AccountKind::Website => {
                let row = website::Entity::find()
                    .filter(website::Column::AccountId.eq(account.id))
                    .one(db)
                    .await?
                    .ok_or(Error::NotFound)?;
                Self::Website { id: row.id, manager_id: row.manager_id }
            }
        })
    }
}

impl Actor {
    /// The session's user in the account it works as. `None` if either is gone.
    pub async fn load(
        db: &impl ConnectionTrait,
        user: user::Model,
        account_id: i64,
        session: session::Handle,
    ) -> Result<Option<Self>, Error> {
        let is_admin = is_admin(db, user.id).await?;
        let link = account_user::Entity::find_by_id((account_id, user.id)).one(db).await?;
        if !is_admin && link.is_none() {
            return Ok(None);
        }
        let account = account::Entity::find_by_id(account_id).one(db).await?;
        let Some(account) = account else { return Ok(None) };
        let scope = Scope::of(db, &account).await?;
        let permissions = link.map(|link| link.permissions.0).unwrap_or_default();
        Ok(Some(Self { user, is_admin, account, scope, permissions, session }))
    }

    pub fn can(&self, permission: Permission) -> bool {
        self.is_admin
            || !concerns(permission, self.account.kind)
            || self.permissions.contains(&permission)
    }

    pub fn require(&self, permission: Permission) -> Result<(), Error> {
        if self.can(permission) { Ok(()) } else { Err(Error::Forbidden) }
    }

    pub fn admin(&self) -> Result<(), Error> {
        if self.scope == Scope::Admin { Ok(()) } else { Err(Error::Forbidden) }
    }

    /// The manager this account is.
    pub fn manager(&self) -> Result<i64, Error> {
        match self.scope {
            Scope::Manager { id } => Ok(id),
            _ => Err(Error::Forbidden),
        }
    }

    /// Managers may need a permission to delete things.
    pub fn manager_who_deletes(&self) -> Result<i64, Error> {
        self.require(Permission::ManagerDelete)?;
        self.manager()
    }

    /// The manager this account is or belongs to.
    pub fn manager_above(&self) -> Result<i64, Error> {
        match self.scope {
            Scope::Admin => Err(Error::Forbidden),
            Scope::Manager { id } => Ok(id),
            Scope::Advertiser { manager_id, .. } | Scope::Website { manager_id, .. } => {
                Ok(manager_id)
            }
        }
    }

    /// The accounts this account's own changes belong to.
    pub async fn owner(&self, db: &impl ConnectionTrait) -> Result<Owner, Error> {
        let (manager_id, manager_account) = match self.scope {
            Scope::Admin => (0, self.account.id),
            Scope::Manager { id } => (id, self.account.id),
            Scope::Advertiser { id, .. } => return Ok(self.advertiser(db, id).await?.owner),
            Scope::Website { id, .. } => return Ok(self.website(db, id).await?.owner),
        };
        Ok(Owner { manager_id, manager_account, advertiser_account: None, website_account: None })
    }

    /// Things of others look as if they did not exist.
    fn sees(
        &self,
        manager: i64,
        advertiser: Option<i64>,
        website: Option<i64>,
    ) -> Result<(), Error> {
        let is_visible = match self.scope {
            Scope::Admin => false,
            Scope::Manager { id } => id == manager,
            Scope::Advertiser { id, .. } => advertiser == Some(id),
            Scope::Website { id, .. } => website == Some(id),
        };
        if is_visible { Ok(()) } else { Err(Error::NotFound) }
    }

    pub async fn advertiser(
        &self,
        db: &impl ConnectionTrait,
        id: i64,
    ) -> Result<Owned<advertiser::Model>, Error> {
        let found = advertiser::Entity::find_by_id(id).find_also_related(manager::Entity);
        let Some((row, Some(manager))) = found.one(db).await? else { return Err(Error::NotFound) };
        self.sees(manager.id, Some(id), None)?;
        let owner = Owner {
            manager_id: manager.id,
            manager_account: manager.account_id,
            advertiser_account: Some(row.account_id),
            website_account: None,
        };
        Ok(Owned { row, owner })
    }

    pub async fn campaign(
        &self,
        db: &impl ConnectionTrait,
        id: i64,
    ) -> Result<Owned<campaign::Model>, Error> {
        let row = campaign::Entity::find_by_id(id).one(db).await?.ok_or(Error::NotFound)?;
        let owner = self.advertiser(db, row.advertiser_id).await?.owner;
        Ok(Owned { row, owner })
    }

    pub async fn banner(
        &self,
        db: &impl ConnectionTrait,
        id: i64,
    ) -> Result<Owned<banner::Model>, Error> {
        let row = banner::Entity::find_by_id(id).one(db).await?.ok_or(Error::NotFound)?;
        let owner = self.campaign(db, row.campaign_id).await?.owner;
        Ok(Owned { row, owner })
    }

    pub async fn tracker(
        &self,
        db: &impl ConnectionTrait,
        id: i64,
    ) -> Result<Owned<tracker::Model>, Error> {
        let row = tracker::Entity::find_by_id(id).one(db).await?.ok_or(Error::NotFound)?;
        let owner = self.advertiser(db, row.advertiser_id).await?.owner;
        Ok(Owned { row, owner })
    }

    pub async fn website(
        &self,
        db: &impl ConnectionTrait,
        id: i64,
    ) -> Result<Owned<website::Model>, Error> {
        let found = website::Entity::find_by_id(id).find_also_related(manager::Entity);
        let Some((row, Some(manager))) = found.one(db).await? else { return Err(Error::NotFound) };
        self.sees(manager.id, None, Some(id))?;
        let owner = Owner {
            manager_id: manager.id,
            manager_account: manager.account_id,
            advertiser_account: None,
            website_account: Some(row.account_id),
        };
        Ok(Owned { row, owner })
    }

    pub async fn zone(
        &self,
        db: &impl ConnectionTrait,
        id: i64,
    ) -> Result<Owned<zone::Model>, Error> {
        let row = zone::Entity::find_by_id(id).one(db).await?.ok_or(Error::NotFound)?;
        let owner = self.website(db, row.website_id).await?.owner;
        Ok(Owned { row, owner })
    }

    /// Only managers deal with rule sets.
    pub async fn rule_set(
        &self,
        db: &impl ConnectionTrait,
        id: i64,
    ) -> Result<Owned<rule_set::Model>, Error> {
        let manager_id = self.manager()?;
        let row = rule_set::Entity::find_by_id(id).one(db).await?;
        let row = row.filter(|row| row.manager_id == manager_id).ok_or(Error::NotFound)?;
        let website_account = match row.website_id {
            Some(id) => self.website(db, id).await?.owner.website_account,
            None => None,
        };
        let owner = Owner {
            manager_id,
            manager_account: self.account.id,
            advertiser_account: None,
            website_account,
        };
        Ok(Owned { row, owner })
    }
}

impl FromRequestParts<Arc<App>> for Actor {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<App>) -> Result<Self, Error> {
        let actor = session::current(app, &parts.headers).await?.ok_or(Error::Unauthenticated)?;
        // All tabs of a browser share a session. One may still show the account another has left.
        let shown = parts.headers.get("x-account").map(|id| id.as_bytes());
        if shown.is_some_and(|id| id != actor.account.id.to_string().as_bytes()) {
            return Err(Error::OtherAccount);
        }
        Ok(actor)
    }
}
