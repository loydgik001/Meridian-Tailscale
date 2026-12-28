use super::Invite;

#[test]
fn invite_mode_is_checked_before_connecting() {
    for (lan, prefix) in [(false, "TS2"), (true, "TSL2")] {
        let code = format!("{prefix}-100.87.1.9-00112233445566778899aabbccddeeff");
        let invite = Invite::parse(&code, lan).unwrap();
        assert_eq!(invite.code(), code);
        assert!(matches!(
            Invite::parse(&code.replacen('2', "1", 1), lan),
            Err("invite")
        ));
        assert_eq!(invite.address, "100.87.1.9:45542".parse().unwrap());
        assert!(matches!(Invite::parse(&code, !lan), Err("modeMismatch")));
        assert!(matches!(
            Invite::parse(&code.replace("100.87", "127.0"), lan),
            Err("invite")
        ));
    }
}
