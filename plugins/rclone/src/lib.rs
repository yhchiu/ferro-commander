//! Plugin for Google Drive, OneDrive and Dropbox. It uses the program rclone, which the
//! user has to install, and which knows how to talk to them.

mod find;
mod fs;
mod login;
mod program;
mod remote;
mod upload;

use ferro_plugin::{
    Choice, ConnectRequest, Field, FieldKind, Manifest, Plugin, Text, User, keys,
    vfs::{ErrorKind, Result, Vfs},
};
use fs::{Habits, RcloneFs};
use login::{Account, Keeping, Service};
use remote::Remote;
use std::sync::Arc;

const SERVICE: &str = "service";

struct RclonePlugin;

fn text(english: &str, chinese: &str) -> Text {
    Text::new(english).with("zh-TW", chinese)
}

impl Plugin for RclonePlugin {
    fn manifest() -> Manifest {
        let choice = |service: Service| Choice::new(service.scheme(), service.name());
        let options = Service::ALL.map(choice).into();
        let mut fields = vec![
            Field::new(
                SERVICE,
                text("Service", "服務"),
                FieldKind::Choice { options },
            )
            .default_value(Service::Google.scheme()),
            Field::new(keys::PATH, text("Folder", "資料夾"), FieldKind::Text),
        ];
        fields.extend(login::client_fields().map(Field::advanced));
        Manifest {
            id: "rclone".into(),
            name: text("Cloud drives", "雲端硬碟"),
            version: env!("CARGO_PKG_VERSION").into(),
            schemes: Service::ALL.map(|it| it.scheme().into()).into(),
            fields,
            asks_for_password: true,
            keeps_login: true,
            uses_proxy: true,
            ..Manifest::default()
        }
    }

    fn connect(request: &ConnectRequest, user: &dyn User) -> Result<Box<dyn Vfs>> {
        let mut services = Service::ALL.into_iter();
        let service = services.find(|service| service.scheme() == request.get(SERVICE));
        let account = Account {
            service: service.unwrap_or(Service::Google),
            client_id: request.get(login::CLIENT_ID).to_owned(),
            client_secret: request.get(login::CLIENT_SECRET).to_owned(),
        };
        Ok(Box::new(connect(request, account, user)?))
    }
}

fn connect(request: &ConnectRequest, mut account: Account, user: &dyn User) -> Result<RcloneFs> {
    let program = find::find(user)?;
    let remote = Arc::new(Remote::start(&program, request.get(keys::PROXY))?);
    let service = account.service;
    let habits = Habits {
        ignores_case: service != Service::Google,
        has_no_folder_times: service == Service::Dropbox,
    };
    let label = format!("{}:/", service.scheme());
    let keeping = Keeping::new(user);
    let folder = request.get(keys::PATH);
    let fs = RcloneFs::new(remote.clone(), &label, folder, habits, keeping);
    let mut greeting = Err(ErrorKind::AuthFailed.into());
    if account.restore(&remote, request.raw(login::KEPT))? {
        greeting = fs.greet();
    }
    match greeting {
        Err(error) if error.kind == ErrorKind::AuthFailed => {
            log::info!("the user has to log in: {error}");
            account.log_in(&remote, user)?;
            fs.greet()?;
        }
        greeting => greeting?,
    }
    Ok(fs)
}

ferro_plugin::export_plugin!(RclonePlugin);

#[cfg(test)]
mod tests;
