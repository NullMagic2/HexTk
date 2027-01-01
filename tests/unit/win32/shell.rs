use super::super::ffi::decode_wide;
use super::*;

#[test]
fn normalize_shell_target_handles_web_mailto_file_unc_and_rejects_invalid() {
    assert_eq!(
        normalize_shell_target("https://example.com/docs?q=1#top").unwrap(),
        "https://example.com/docs?q=1#top"
    );
    assert_eq!(
        normalize_shell_target("mailto:alice@example.com?subject=Hi").unwrap(),
        "mailto:alice@example.com?subject=Hi"
    );
    assert_eq!(
        normalize_shell_target("file:///C:/Users/Alice/My%20Doc.pdf").unwrap(),
        r"C:\Users\Alice\My Doc.pdf"
    );
    assert_eq!(
        normalize_shell_target("file://server/share/a.txt").unwrap(),
        r"\\server\share\a.txt"
    );
    assert_eq!(
        normalize_shell_target("file://localhost/D:/Work/file%231.txt").unwrap(),
        r"D:\Work\file#1.txt"
    );
    assert_eq!(normalize_shell_target(r"C:\Temp\demo.txt").unwrap(), r"C:\Temp\demo.txt");
    assert_eq!(normalize_shell_target("éééé/doc.pdf").unwrap(), "éééé/doc.pdf");

    assert_eq!(normalize_shell_target("").unwrap_err().kind(), ErrorKind::InvalidText);
    assert_eq!(normalize_shell_target("   ").unwrap_err().kind(), ErrorKind::InvalidText);
    assert_eq!(
        normalize_shell_target("https://bad\0host").unwrap_err().kind(),
        ErrorKind::InvalidText
    );
    assert_eq!(
        normalize_shell_target("https://bad\nhost").unwrap_err().kind(),
        ErrorKind::InvalidText
    );
    assert_eq!(
        normalize_shell_target("file:///C:/bad%00.txt").unwrap_err().kind(),
        ErrorKind::InvalidText
    );
}

#[test]
fn shell_execute_error_code_classification() {
    assert_eq!(shell_execute_error_kind(SE_ERR_FNF), ErrorKind::NotFound);
    assert_eq!(shell_execute_error_kind(SE_ERR_PNF), ErrorKind::NotFound);
    assert_eq!(shell_execute_error_kind(SE_ERR_DLLNOTFOUND), ErrorKind::NotFound);
    assert_eq!(shell_execute_error_kind(SE_ERR_ACCESSDENIED), ErrorKind::PermissionDenied);
    assert_eq!(shell_execute_error_kind(SE_ERR_NOASSOC), ErrorKind::Unsupported);
    assert_eq!(shell_execute_error_kind(SE_ERR_ASSOCINCOMPLETE), ErrorKind::Unsupported);
    assert_eq!(shell_execute_error_kind(SE_ERR_SHARE), ErrorKind::Busy);
    assert_eq!(shell_execute_error_kind(SE_ERR_DDEBUSY), ErrorKind::Busy);
    assert_eq!(shell_execute_error_kind(SE_ERR_OOM), ErrorKind::Unavailable);
    assert_eq!(shell_execute_error_kind(ERROR_BAD_FORMAT), ErrorKind::InvalidArgument);
    assert_eq!(shell_execute_error_kind(SE_ERR_DDEFAIL), ErrorKind::Native);
}

#[test]
fn file_dialog_request_options_and_filter_spec_encoding() {
    assert_eq!(compute_file_dialog_options(Win32FileDialogMode::OpenFile), FOS_FORCEFILESYSTEM);
    assert_eq!(
        compute_file_dialog_options(Win32FileDialogMode::OpenMultiple),
        FOS_FORCEFILESYSTEM | FOS_ALLOWMULTISELECT
    );
    assert_eq!(
        compute_file_dialog_options(Win32FileDialogMode::SelectFolder),
        FOS_FORCEFILESYSTEM | FOS_PICKFOLDERS
    );
    assert_eq!(
        compute_file_dialog_options(Win32FileDialogMode::SaveFile),
        FOS_FORCEFILESYSTEM | FOS_OVERWRITEPROMPT
    );

    let req = Win32FileDialogRequest {
        owner_hwnd: 0,
        mode: Win32FileDialogMode::OpenFile,
        title: Some("Open Image".to_owned()),
        default_name: None,
        filters: vec![
            Win32FileFilter { name: "Images".to_owned(), pattern: "*.png, *.jpg; *.webp".to_owned() },
            Win32FileFilter { name: "".to_owned(), pattern: "".to_owned() },
        ],
    };
    let encoded = encode_file_filter_specs(&req.filters);
    assert_eq!(encoded.len(), 2);
    assert_eq!(decode_wide(&encoded[0].name_wide), "Images");
    assert_eq!(decode_wide(&encoded[0].spec_wide), "*.png;*.jpg;*.webp");
    assert_eq!(encoded[0].name_wide.last(), Some(&0));
    assert_eq!(encoded[0].spec_wide.last(), Some(&0));
    assert_eq!(decode_wide(&encoded[1].name_wide), "All Files");
    assert_eq!(decode_wide(&encoded[1].spec_wide), "*.*");
}
