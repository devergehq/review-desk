//! Safe mode, in a program of its own: the variable counts for the whole process.

use review_desk_server::allele::Allele;

#[test]
fn in_safe_mode_no_socket_is_asked_whoever_names_it() {
    let asked = || {
        [
            Allele::at("/nowhere/control.sock"),
            Allele::across_macs("/nowhere/sessions.sock"),
        ]
        .map(|allele| (allele.socket().is_some(), allele.is_across_macs()))
    };
    std::env::remove_var("MILLRYTE_SAFE_MODE");
    assert_eq!(asked(), [(true, false), (true, true)]);
    std::env::set_var("MILLRYTE_SAFE_MODE", "1");
    assert_eq!(asked(), [(false, false), (false, false)]);
}
