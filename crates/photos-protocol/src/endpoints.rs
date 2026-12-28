//! Hosts and paths. Paths are relative so tests can point them at a mock server.

pub const AUTH_HOST: &str = "https://android.googleapis.com";
pub const SETUP_AUTH_HOST: &str = "https://android.clients.google.com";
pub const DATA_HOST: &str = "https://photosdata-pa.googleapis.com";
pub const UPLOAD_HOST: &str = "https://photos.googleapis.com";
pub const THUMBNAIL_HOST: &str = "https://ap2.googleusercontent.com";
/// Google's own sign-in page for adding an account to a device.
pub const EMBEDDED_SETUP_URL: &str = "https://accounts.google.com/EmbeddedSetup";

pub const AUTH: &str = "/auth";
pub const UPLOAD: &str = "/data/upload/uploadmedia/interactive";
pub const FIND_BY_HASH: &str = "/6439526531001121323/5084965799730810217";
pub const CREATE_MEDIA_ITEMS: &str = "/6439526531001121323/16538846908252377752";
pub const CREATE_ALBUM: &str = "/6439526531001121323/8386163679468898444";
pub const ADD_TO_ALBUM: &str = "/6439526531001121323/484917746253879292";
pub const LIBRARY_SYNC: &str = "/6439526531001121323/18047484249733410717";
pub const TRASH_OR_RESTORE: &str = "/6439526531001121323/17490284929287180316";
pub const SET_CAPTION: &str = "/6439526531001121323/1552790390512470739";
pub const SET_FAVORITE: &str = "/6439526531001121323/5144645502632292153";
pub const SET_ARCHIVED: &str = "/6439526531001121323/6715446385130606868";
pub const PREPARE_DOWNLOAD: &str =
    "/$rpc/social.frontend.photos.preparedownloaddata.v1.PhotosPrepareDownloadDataService/PhotosPrepareDownload";

/// Hosts that may serve original bytes.
pub const DOWNLOAD_HOST_SUFFIXES: [&str; 2] = ["googleusercontent.com", "googlevideo.com"];

pub const PHOTOS_PACKAGE: &str = "com.google.android.apps.photos";
pub const CLIENT_VERSION_CODE: u32 = 49_029_607;
pub const ANDROID_API_VERSION: u32 = 28;

pub fn user_agent(language: &str) -> String {
    format!(
        "{PHOTOS_PACKAGE}/{CLIENT_VERSION_CODE} (Linux; U; Android 9; {language}; Pixel XL; Build/PQ2A.190205.001; Cronet/127.0.6510.5) (gzip)"
    )
}

pub fn is_download_host(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    DOWNLOAD_HOST_SUFFIXES.iter().any(|suffix| host == *suffix || host.strip_suffix(suffix).is_some_and(|rest| rest.ends_with('.')))
}

#[cfg(test)]
mod tests {
    use super::is_download_host;

    #[test]
    fn only_google_download_hosts_are_accepted() {
        assert!(is_download_host("lh3.googleusercontent.com"));
        assert!(is_download_host("GOOGLEVIDEO.com"));
        assert!(!is_download_host("evilgoogleusercontent.com"));
        assert!(!is_download_host("googleusercontent.com.evil.example"));
    }
}
