pub fn is_compatible_protocol_version(version: &str) -> bool {
    fn valid_identifiers(value: &str, reject_numeric_leading_zero: bool) -> bool {
        !value.is_empty()
            && value.split('.').all(|identifier| {
                !identifier.is_empty()
                    && identifier
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                    && (!reject_numeric_leading_zero
                        || !identifier.bytes().all(|byte| byte.is_ascii_digit())
                        || identifier.len() == 1
                        || !identifier.starts_with('0'))
            })
    }

    let mut build_parts = version.split('+');
    let base = build_parts.next().unwrap_or_default();
    if let Some(build) = build_parts.next()
        && (!valid_identifiers(build, false) || build_parts.next().is_some())
    {
        return false;
    }

    let core = match base.split_once('-') {
        Some((core, prerelease)) if valid_identifiers(prerelease, true) => core,
        Some(_) => return false,
        None => base,
    };

    // These are text identifiers. Compatibility needs no numeric conversion.
    let mut components = core.split('.');
    let valid_number = |value: &str| {
        !value.is_empty()
            && (value.len() == 1 || !value.starts_with('0'))
            && value.bytes().all(|byte| byte.is_ascii_digit())
    };
    components.next() == Some("3")
        && components.next().is_some_and(valid_number)
        && components.next().is_some_and(valid_number)
        && components.next().is_none()
}
