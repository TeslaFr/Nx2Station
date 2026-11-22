//! The steps of the console tutorial, the three address modes and the example
//! values shown on the mirrored console screen. Pure logic, no drawing.

use std::net::Ipv4Addr;

/// How the console gets its address: automatically, fixed with Internet, or
/// fixed without Internet (a gateway that leads nowhere).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Auto,
    Static,
    Offline,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Auto, Mode::Static, Mode::Offline];

    pub fn key(self) -> &'static str {
        match self {
            Mode::Auto => "auto",
            Mode::Static => "static",
            Mode::Offline => "offline",
        }
    }
}

/// A text field edited with the on-screen keyboard or keypad.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    ConnectionName,
    Password,
    StaticIp,
    DnsPrimary,
}

/// A pop-up list opened over the manual-setup form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Popup {
    Security,
    Ipv4,
    Dns,
}

/// What the console screen shows at a given step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Home,
    Settings,
    Networks {
        with_new: bool,
    },
    Keyboard {
        field: Field,
    },
    Keypad {
        field: Field,
    },
    Form {
        lvl: u8,
        top: Option<&'static str>,
        focus: Option<&'static str>,
        popup: Option<Popup>,
        dialog_saved: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    pub id: &'static str,
    /// Modes in which the step appears; `None` means all of them.
    pub modes: Option<&'static [Mode]>,
    pub screen: Screen,
}

const fn form(
    lvl: u8,
    top: Option<&'static str>,
    focus: Option<&'static str>,
    popup: Option<Popup>,
) -> Screen {
    Screen::Form {
        lvl,
        top,
        focus,
        popup,
        dialog_saved: false,
    }
}

const FIXED: &[Mode] = &[Mode::Static, Mode::Offline];
const ONLINE: &[Mode] = &[Mode::Static];
const OFFLINE: &[Mode] = &[Mode::Offline];
const AUTO: &[Mode] = &[Mode::Auto];

pub const STEPS: [Step; 18] = [
    Step {
        id: "home",
        modes: None,
        screen: Screen::Home,
    },
    Step {
        id: "internet",
        modes: None,
        screen: Screen::Settings,
    },
    Step {
        id: "manual",
        modes: None,
        screen: Screen::Networks { with_new: false },
    },
    Step {
        id: "name",
        modes: None,
        screen: Screen::Keyboard {
            field: Field::ConnectionName,
        },
    },
    Step {
        id: "ssid",
        modes: None,
        screen: form(2, None, Some("ssid"), None),
    },
    Step {
        id: "security",
        modes: None,
        screen: form(2, None, Some("security"), Some(Popup::Security)),
    },
    Step {
        id: "password",
        modes: None,
        screen: Screen::Keyboard {
            field: Field::Password,
        },
    },
    Step {
        id: "ipv6",
        modes: None,
        screen: form(5, Some("security"), Some("ipv6"), None),
    },
    Step {
        id: "ipv4Mode",
        modes: Some(FIXED),
        screen: form(5, Some("password"), Some("ipv4"), Some(Popup::Ipv4)),
    },
    Step {
        id: "ipAddress",
        modes: Some(FIXED),
        screen: Screen::Keypad {
            field: Field::StaticIp,
        },
    },
    Step {
        id: "subnetMask",
        modes: Some(FIXED),
        screen: form(8, Some("ipAddress"), Some("subnetMask"), None),
    },
    Step {
        id: "gateway",
        modes: Some(ONLINE),
        screen: form(9, Some("ipAddress"), Some("gateway"), None),
    },
    Step {
        id: "gatewayOffline",
        modes: Some(OFFLINE),
        screen: form(9, Some("ipAddress"), Some("gateway"), None),
    },
    Step {
        id: "dnsMode",
        modes: Some(AUTO),
        screen: form(5, Some("ipAddress"), Some("dnsSettings"), Some(Popup::Dns)),
    },
    Step {
        id: "dnsPrimary",
        modes: None,
        screen: Screen::Keypad {
            field: Field::DnsPrimary,
        },
    },
    Step {
        id: "autoConnect",
        modes: None,
        screen: form(13, Some("end"), Some("autoConnect"), None),
    },
    Step {
        id: "save",
        modes: None,
        screen: Screen::Form {
            lvl: 13,
            top: Some("dns"),
            focus: None,
            popup: None,
            dialog_saved: true,
        },
    },
    Step {
        id: "done",
        modes: None,
        screen: Screen::Networks { with_new: true },
    },
];

/// The steps shown in `mode`, in order.
pub fn steps_for(mode: Mode) -> Vec<&'static Step> {
    STEPS
        .iter()
        .filter(|s| s.modes.is_none_or(|m| m.contains(&mode)))
        .collect()
}

/// Which fields of the manual-setup form are filled in at a given progress.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FormState {
    pub name: bool,
    pub ssid: bool,
    pub wpa2: bool,
    pub pwd: bool,
    pub ipv6: bool,
    pub ip_manual: bool,
    pub ia: bool,
    pub im: bool,
    pub ig: bool,
    pub dns_manual: bool,
    pub p: bool,
    pub auto_connect: bool,
}

pub fn form_state(lvl: u8, mode: Mode) -> FormState {
    let fixed = mode != Mode::Auto;
    FormState {
        name: lvl >= 1,
        ssid: lvl >= 2,
        wpa2: lvl >= 3,
        pwd: lvl >= 4,
        ipv6: lvl < 5,
        ip_manual: fixed && lvl >= 6,
        ia: fixed && lvl >= 7,
        im: fixed && lvl >= 8,
        ig: fixed && lvl >= 9,
        dns_manual: (fixed && lvl >= 6) || lvl >= 10,
        p: lvl >= 11,
        auto_connect: lvl < 13,
    }
}

/// Example values for the screens, derived from the PC's own address so the
/// examples sit on the user's network but never collide with the PC.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Values {
    pub connection_name: &'static str,
    pub ssid: &'static str,
    pub networks: [&'static str; 2],
    pub dns_primary: Ipv4Addr,
    pub static_ip: Ipv4Addr,
    pub subnet_mask: Ipv4Addr,
    pub gateway: Ipv4Addr,
    pub fake_gateway: Ipv4Addr,
}

impl Values {
    pub fn for_pc(pc: Ipv4Addr) -> Self {
        let [a, b, c, last] = pc.octets();
        let with = |preferred: u8, alternative: u8| {
            Ipv4Addr::new(
                a,
                b,
                c,
                if last == preferred {
                    alternative
                } else {
                    preferred
                },
            )
        };
        Values {
            connection_name: "Switch-DNS",
            ssid: "Box-1234",
            networks: ["Box-1234", "Box-1234-5G"],
            dns_primary: pc,
            static_ip: with(50, 51),
            subnet_mask: Ipv4Addr::new(255, 255, 255, 0),
            gateway: with(1, 254),
            fake_gateway: with(250, 251),
        }
    }

    /// The value behind a `{v:key}` placeholder of the step texts. The mode is
    /// kept for callers that pick per mode; every key here is mode-independent.
    pub fn get(&self, key: &str, _mode: Mode) -> Option<String> {
        Some(match key {
            "connectionName" => self.connection_name.to_string(),
            "ssid" => self.ssid.to_string(),
            "dnsPrimary" => self.dns_primary.to_string(),
            "dnsPrimaryPadded" => pad_ip(self.dns_primary),
            "staticIp" => self.static_ip.to_string(),
            "subnetMask" => self.subnet_mask.to_string(),
            "gateway" => self.gateway.to_string(),
            "fakeGateway" => self.fake_gateway.to_string(),
            _ => return None,
        })
    }
}

/// Zero-padded to three digits per octet, the way the console displays it.
pub fn pad_ip(ip: Ipv4Addr) -> String {
    let [a, b, c, d] = ip.octets();
    format!("{a:03}.{b:03}.{c:03}.{d:03}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_follow_the_mode() {
        assert_eq!(steps_for(Mode::Auto).len(), 13);
        assert_eq!(steps_for(Mode::Static).len(), 16);
        assert_eq!(steps_for(Mode::Offline).len(), 16);
        let ids = |m| steps_for(m).iter().map(|s| s.id).collect::<Vec<_>>();
        assert!(ids(Mode::Auto).contains(&"dnsMode") && !ids(Mode::Auto).contains(&"gateway"));
        assert!(
            ids(Mode::Static).contains(&"gateway")
                && !ids(Mode::Static).contains(&"gatewayOffline")
        );
        assert!(
            ids(Mode::Offline).contains(&"gatewayOffline")
                && !ids(Mode::Offline).contains(&"dnsMode")
        );
        assert!(STEPS.iter().all(|s| s.id != "dnsSecondary"));
    }

    #[test]
    fn the_form_fills_up_with_the_level() {
        let s = form_state(5, Mode::Auto);
        assert!(s.name && s.ssid && s.wpa2 && s.pwd && !s.ipv6 && !s.ip_manual && !s.dns_manual);
        assert!(form_state(10, Mode::Auto).dns_manual);
        let s = form_state(6, Mode::Static);
        assert!(s.ip_manual && s.dns_manual && !s.ia);
        assert!(form_state(13, Mode::Auto).p && !form_state(13, Mode::Auto).auto_connect);
    }

    #[test]
    fn addresses_are_padded_like_the_console() {
        assert_eq!(pad_ip(Ipv4Addr::new(192, 168, 1, 27)), "192.168.001.027");
    }

    #[test]
    fn examples_follow_the_pc_network_and_never_equal_the_pc() {
        let v = Values::for_pc(Ipv4Addr::new(10, 0, 3, 27));
        assert_eq!(
            (v.static_ip, v.gateway, v.fake_gateway, v.dns_primary),
            (
                [10, 0, 3, 50].into(),
                [10, 0, 3, 1].into(),
                [10, 0, 3, 250].into(),
                [10, 0, 3, 27].into()
            )
        );
        for last in [1u8, 50, 250] {
            let pc = Ipv4Addr::new(192, 168, 1, last);
            let v = Values::for_pc(pc);
            assert!(![v.static_ip, v.gateway, v.fake_gateway].contains(&pc));
        }
        assert_eq!(
            v.get("dnsPrimaryPadded", Mode::Auto).as_deref(),
            Some("010.000.003.027")
        );
        assert_eq!(v.get("nope", Mode::Auto), None);
    }
}
