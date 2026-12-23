//! Passwords of archives. They protect the contents of files, and sometimes the names.

use ferro_plugin::{Field, FieldKind, FileRequest, Question, Text, User, keys, vfs::Result};

/// Finds the right password: the one that comes with the request, or one that the user
/// knows. Returns `None` if the user has none, but wants to see what there is. Nothing can
/// be seen if the names are encrypted as well.
pub fn find(
    request: &FileRequest,
    user: &dyn User,
    has_hidden_names: bool,
    mut is_right: impl FnMut(&str) -> Result<bool>,
) -> Result<Option<String>> {
    let mut is_wrong = false;
    let mut password = request.values.get(keys::PASSWORD).cloned();
    loop {
        match password {
            Some(password) if password.is_empty() => {
                if !has_hidden_names {
                    return Ok(None);
                }
            }
            Some(password) if is_right(&password)? => return Ok(Some(password)),
            Some(_) => is_wrong = true,
            None => {}
        }
        let answer = user.ask(&question(request, has_hidden_names, is_wrong))?;
        password = Some(answer.get(keys::PASSWORD).to_owned());
    }
}

fn question(request: &FileRequest, has_hidden_names: bool, is_wrong: bool) -> Question {
    let without = Text::new("Without the password, you can only see the names of the files.")
        .with("zh-TW", "沒有密碼時只能看到檔名。");
    let hidden =
        Text::new("The names of the files are encrypted as well.").with("zh-TW", "檔名也加密了。");
    let wrong = Text::new("That was not the right password. Try again.")
        .with("zh-TW", "密碼不正確，請再試一次。");
    let label = Text::new("Password").with("zh-TW", "密碼");
    Question {
        title: Text::new("Encrypted archive").with("zh-TW", "加密的壓縮檔"),
        text: match (is_wrong, has_hidden_names) {
            (true, _) => wrong,
            (false, true) => hidden,
            (false, false) => without,
        },
        detail: request.path.name().unwrap_or_default().to_owned(),
        fields: vec![Field::new(keys::PASSWORD, label, FieldKind::Password)],
        accept: Text::new("Open").with("zh-TW", "開啟"),
        ..Question::default()
    }
}
