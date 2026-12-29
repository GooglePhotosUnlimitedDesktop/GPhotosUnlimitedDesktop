mod about;
mod accounts;
mod backup;
mod doctor;
mod downloads;
mod duplicates;
mod library;
mod metadata;
mod overview;
mod proof;
mod recovery;
mod replicate;
mod settings;
mod transfers;
mod upload;

use crate::text;
use domain::AccountId;
use gpui_kit::assets::IconName;
use gpui_kit::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Destination {
    Overview,
    Upload,
    Backup,
    Downloads,
    Library,
    Recovery,
    Replicate,
    Duplicates,
    Metadata,
    Doctor,
    Transfers,
    Accounts,
    Settings,
    About,
}

impl Destination {
    pub const ALL: [Self; 14] = [
        Self::Overview,
        Self::Upload,
        Self::Backup,
        Self::Downloads,
        Self::Library,
        Self::Recovery,
        Self::Replicate,
        Self::Duplicates,
        Self::Metadata,
        Self::Doctor,
        Self::Transfers,
        Self::Accounts,
        Self::Settings,
        Self::About,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Overview => "overview",
            Self::Upload => "upload",
            Self::Backup => "backup",
            Self::Downloads => "downloads",
            Self::Library => "library",
            Self::Recovery => "recovery",
            Self::Replicate => "replicate",
            Self::Duplicates => "duplicates",
            Self::Metadata => "metadata",
            Self::Doctor => "doctor",
            Self::Transfers => "transfers",
            Self::Accounts => "accounts",
            Self::Settings => "settings",
            Self::About => "about",
        }
    }

    pub fn title(self) -> String {
        text::dynamic("nav", self.id())
    }

    /// Whether the page shows one account, instead of files or all of them.
    pub fn is_of_an_account(self) -> bool {
        !matches!(self, Self::Accounts | Self::Settings | Self::About | Self::Duplicates | Self::Metadata | Self::Transfers)
    }

    pub fn icon(self) -> IconName {
        match self {
            Self::Overview => IconName::LayoutDashboard,
            Self::Upload => IconName::Upload,
            Self::Backup => IconName::FolderSync,
            Self::Downloads => IconName::Download,
            Self::Library => IconName::Images,
            Self::Recovery => IconName::HardDriveUpload,
            Self::Replicate => IconName::Replace,
            Self::Duplicates => IconName::CopyCheck,
            Self::Metadata => IconName::Tags,
            Self::Doctor => IconName::Stethoscope,
            Self::Transfers => IconName::ArrowUpDown,
            Self::Accounts => IconName::UsersRound,
            Self::Settings => IconName::Settings,
            Self::About => IconName::Info,
        }
    }

    /// The filled form, for the page that is open.
    pub fn open_icon(self) -> SharedString {
        self.icon().path().replace(".svg", "-fill.svg").into()
    }
}

/// Opens a page. `None` when it needs an account and there is none.
pub fn build(destination: Destination, account: Option<AccountId>, window: &mut Window, cx: &mut App) -> Option<AnyView> {
    Some(match destination {
        Destination::Accounts => cx.new(|cx| accounts::Accounts::new(window, cx)).into(),
        Destination::Settings => cx.new(|cx| settings::Settings::new(window, cx)).into(),
        Destination::About => cx.new(|_| about::About).into(),
        Destination::Duplicates => cx.new(|cx| duplicates::Duplicates::new(window, cx)).into(),
        Destination::Metadata => cx.new(|cx| metadata::Metadata::new(window, cx)).into(),
        Destination::Transfers => cx.new(|cx| transfers::Transfers::new(window, cx)).into(),
        _ => return build_for(destination, account?, window, cx),
    })
}

fn build_for(destination: Destination, account: AccountId, window: &mut Window, cx: &mut App) -> Option<AnyView> {
    Some(match destination {
        Destination::Overview => cx.new(|cx| overview::Overview::new(account, window, cx)).into(),
        Destination::Upload => cx.new(|cx| upload::Upload::new(account, window, cx)).into(),
        Destination::Backup => cx.new(|cx| backup::Backup::new(account, window, cx)).into(),
        Destination::Downloads => cx.new(|cx| downloads::Downloads::new(account, window, cx)).into(),
        Destination::Library => cx.new(|cx| library::Library::new(account, window, cx)).into(),
        Destination::Recovery => cx.new(|cx| recovery::Recovery::new(account, window, cx)).into(),
        Destination::Replicate => cx.new(|cx| replicate::Replicate::new(account, window, cx)).into(),
        Destination::Doctor => cx.new(|cx| doctor::Doctor::new(account, window, cx)).into(),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::Destination;
    use crate::icons::Icons;
    use gpui_kit::AssetSource;

    /// A missing icon draws nothing and reports nothing.
    #[test]
    fn every_page_has_its_icons() {
        for destination in Destination::ALL {
            for path in [destination.icon().path(), destination.open_icon()] {
                assert!(Icons.load(&path).is_ok_and(|icon| icon.is_some()), "{path}");
            }
        }
    }
}
