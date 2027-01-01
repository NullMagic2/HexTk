use super::*;

#[test]
fn toolkit_error_preserves_kind_domain_detail_and_source() {
    let io_err = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "denied");
    let err: ToolkitError = io_err.into();
    assert_eq!(err.kind(), ErrorKind::PermissionDenied);
    assert_eq!(err.domain(), ErrorDomain::Io);
    assert!(err.source().is_some());
    assert!(err.to_string().contains("[io] PermissionDenied"));

    let cycle = ToolkitError::new(ErrorDomain::Menu, ErrorKind::Cycle, "submenu cycle");
    assert!(cycle.is(ErrorKind::Cycle));
    assert_eq!(cycle.domain(), ErrorDomain::Menu);
    assert_eq!(cycle.detail(), "submenu cycle");
    assert!(cycle.source().is_none());
    assert_eq!(cycle.to_string(), "[menu] Cycle: submenu cycle");
}

#[test]
fn toolkit_result_propagates_across_subsystems() {
    fn inner() -> ToolkitResult<()> {
        let io_err = std::io::Error::new(std::io::ErrorKind::NotFound, "missing file");
        Err(io_err)?;
        Ok(())
    }
    let err = inner().unwrap_err();
    assert_eq!(err.kind(), ErrorKind::NotFound);
    assert_eq!(err.domain(), ErrorDomain::Io);
}
