//! Checks a link once before handing it to a daemon that fetches it itself. `check_link`, `check`: refuse bad schemes
//! and private addresses; unresolved names pass, and the daemon's redirects go unchecked.

use std::str::FromStr;
use std::sync::Arc;

use reqwest::dns::{Name, Resolve};
use rmlx_types::Role;

use crate::{Allow, Guard, Refused, System, Url, check_scheme};

pub async fn check_link(url: &Url, role: Role, allow_private_urls: bool) -> Result<(), Refused> {
    check(url, Allow::user(role, allow_private_urls), Arc::new(System)).await
}

async fn check(url: &Url, allow: Allow, resolver: Arc<dyn Resolve>) -> Result<(), Refused> {
    check_scheme(url, &[])?;
    if matches!(allow, Allow::Any) {
        return Ok(());
    }
    allow.host(url)?;
    let Some(name) = url.domain().and_then(|domain| Name::from_str(domain).ok()) else { return Ok(()) };
    match (Guard { inner: resolver, allow }).resolve(name).await {
        Err(error) => error.downcast::<Refused>().map_or(Ok(()), |refused| Err(*refused)),
        Ok(_) => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;

    use reqwest::dns::{Addrs, Resolving};

    use super::*;

    struct Private;

    impl Resolve for Private {
        fn resolve(&self, _: Name) -> Resolving {
            Box::pin(async { Ok(Box::new(std::iter::once(SocketAddr::from(([10, 0, 0, 1], 0)))) as Addrs) })
        }
    }

    #[tokio::test]
    async fn a_users_private_link_is_refused_and_the_owners_passes() {
        let user = Allow::user(Role::User, false);
        let literal = Url::parse("http://127.0.0.1/a").unwrap();
        let named = Url::parse("http://intranet.test/a").unwrap();
        assert!(matches!(check(&literal, user, Arc::new(Private)).await, Err(Refused::Address(_))));
        assert!(matches!(check(&named, user, Arc::new(Private)).await, Err(Refused::Address(_))));
        assert_eq!(check(&named, Allow::user(Role::Owner, true), Arc::new(Private)).await, Ok(()));
        assert_eq!(check_link(&literal, Role::Owner, true).await, Ok(()));
    }
}
