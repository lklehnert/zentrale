//! Settings URLs are independent of the order of navigation items. A detail
//! keeps its published address even when it moves to a different group.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Area {
    General,
    Models,
    Usage,
    Work,
    Git,
    Accounts,
    Rules,
    Connections,
}

use Area::*;

const PERSONAL: &[Area] = &[General, Models, Usage, Work, Git];
const ADMIN: &[Area] = &[Accounts, Models, Rules, Work, Connections, Usage];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Detail {
    Memory,
    Providers,
    Defaults,
    Releases,
    Report,
    GitProviders,
    Identity,
    Shares,
    Vpn,
    Retention,
    Instructions,
    Private,
    Storage,
    Python,
    Web,
    Humanizer,
}

impl Detail {
    pub fn path(self) -> &'static str {
        match self {
            Self::Memory => "conversations/memory",
            Self::Providers => "models/providers",
            Self::Defaults => "models/defaults",
            Self::Releases => "models/releases",
            Self::Report => "usage/report",
            Self::GitProviders => "connections/git",
            Self::Identity => "connections/git-identity",
            Self::Shares => "connections/domainshares",
            Self::Vpn => "connections/vpn",
            Self::Retention => "conversations/retention",
            Self::Instructions => "conversations/instructions",
            Self::Private => "conversations/private",
            Self::Storage => "conversations/workspaces",
            Self::Python => "conversations/python",
            Self::Web => "models/search",
            Self::Humanizer => "models/humanizer",
        }
    }
}

impl Area {
    fn path(self) -> &'static str {
        match self {
            General => "appearance",
            Models => "models",
            Usage => "usage",
            Work => "machines",
            Git => "git",
            Accounts => "users",
            Rules => "conversations",
            Connections => "connections",
        }
    }

    pub fn details(self, global: bool) -> &'static [Detail] {
        match self {
            General => &[Detail::Memory],
            Models if global => &[Detail::Releases, Detail::Providers],
            Models => &[Detail::Defaults, Detail::Providers],
            Usage => &[Detail::Report],
            Work if global => &[Detail::Python],
            Work => &[Detail::Storage],
            Git => &[Detail::Identity, Detail::GitProviders],
            Accounts => &[],
            Rules => &[
                Detail::Retention,
                Detail::Instructions,
                Detail::Private,
                Detail::Web,
                Detail::Humanizer,
            ],
            Connections => &[Detail::GitProviders, Detail::Shares, Detail::Vpn],
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct SettingsRoute {
    pub global: bool,
    pub page: Option<Area>,
    pub detail: Option<Detail>,
}

impl SettingsRoute {
    pub fn index(global: bool) -> Self {
        Self {
            global,
            page: None,
            detail: None,
        }
    }

    pub fn areas(self) -> &'static [Area] {
        if self.global { ADMIN } else { PERSONAL }
    }

    pub fn selected(self) -> Area {
        self.page.unwrap_or(self.areas()[0])
    }

    pub fn select(self, area: Area) -> Self {
        Self {
            page: Some(area),
            detail: None,
            ..self
        }
    }

    pub fn with_detail(self, path: Detail) -> Self {
        debug_assert!(self.selected().details(self.global).contains(&path));
        Self {
            page: Some(self.selected()),
            detail: Some(path),
            ..self
        }
    }

    pub fn parse(hash: &str, admin: bool) -> Option<Self> {
        let path = hash.split('?').next()?.trim_end_matches('/');
        if path == "#/settings" {
            return Some(Self::index(false));
        }
        let scoped = path.strip_prefix("#/settings/")?;
        let (scope, rest) = scoped.split_once('/').unwrap_or((scoped, ""));
        let route = match scope {
            "admin" if admin => Self::index(true),
            "personal" => Self::index(false),
            _ => return Some(Self::index(false)),
        };
        for &area in route.areas() {
            if area.path() == rest {
                return Some(route.select(area));
            }
            if let Some(&path) = area
                .details(route.global)
                .iter()
                .find(|&&path| path.path() == rest)
            {
                return Some(route.select(area).with_detail(path));
            }
        }
        Some(match rest {
            "machines/hosts" | "machines/pools" => route.select(Work),
            "connections" if !route.global => route.select(Git),
            "conversations" if !route.global => route.select(General),
            "users/accounts" if route.global => route.select(Accounts),
            _ => route,
        })
    }

    pub fn path(self) -> String {
        let scope = if self.global { "admin" } else { "personal" };
        let mut path = format!("#/settings/{scope}");
        if let Some(area) = self.page {
            path.push('/');
            path.push_str(self.detail.map_or(area.path(), Detail::path));
        }
        path
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_pages_and_details_round_trip_and_respect_roles() {
        for global in [false, true] {
            let root = SettingsRoute::index(global);
            let check = |route: SettingsRoute| {
                assert_eq!(SettingsRoute::parse(&route.path(), true), Some(route));
                let allowed = if global {
                    SettingsRoute::index(false)
                } else {
                    route
                };
                assert_eq!(SettingsRoute::parse(&route.path(), false), Some(allowed));
            };
            check(root);
            for &area in root.areas() {
                let route = root.select(area);
                check(route);
                for &detail in area.details(global) {
                    check(route.with_detail(detail));
                }
            }
        }
    }

    #[test]
    fn old_bookmarks_open_the_new_group() {
        for (path, area) in [
            ("personal/conversations/memory", General),
            ("personal/connections/git-identity", Git),
            ("personal/conversations/workspaces", Work),
            ("admin/machines/pools", Work),
            ("admin/models/search", Rules),
            ("admin/conversations/python", Work),
        ] {
            let route = SettingsRoute::parse(&format!("#/settings/{path}/?x"), true).unwrap();
            assert_eq!(route.page, Some(area));
        }
        assert_eq!(
            SettingsRoute::parse("#/settings/personal/models/releases", true),
            Some(SettingsRoute::index(false))
        );
        assert_eq!(SettingsRoute::parse("#/chat/x", true), None);
    }
}
