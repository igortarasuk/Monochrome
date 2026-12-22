use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{column, container, row, space};
use iced::{Element, Length};
use mono_core::redact::Masked;
use mono_sync::cert::CertInfo;
use mono_sync::control::{KeyView, Keys};
use mono_sync::queue::{Live, Status};

use super::cert::{names_of, subject_of, valid_line};
use super::{Invite, Log, Msg, Snap, SyncView, hhmm, host_of, log_of};
use crate::icons::ui::{self, Ui};
use crate::kit;
use crate::theme::{self, Look, color};
use crate::views::share::{self, Badge};

pub(super) const PROFILE: &str = "Profile";
pub(super) const PROFILE_NOTE: &str =
    "enrolment, personal log and tenants of this profile only; switch the profile in the rail";
pub(super) const SERVICE: &str = "Service";
pub(super) const SERVER: &str = "Server";
pub(super) const THIS_DEVICE: &str = "This device";
pub(super) const PERSONAL_LOG: &str = "Personal log";
pub(super) const TENANTS: &str = "Tenants";
pub(super) const RUNNING: &str = "running";
pub(super) const NOT_RUNNING: &str = "not running";
pub(super) const START: &str = "Start";
pub(super) const WAIT_NOTE: &str = "writes wait in the app until it runs";
pub(super) const ENROLLED: &str = "enrolled";
pub(super) const NOT_ENROLLED: &str = "not enrolled";
pub(super) const JOIN: &str = "Join";
pub(super) const ENROLL: &str = "Enroll";
pub(super) const CODE_NOTE: &str = "enrolls this device or joins a tenant";
pub(super) const CA_NOTE: &str = "the server's CA (PEM), printed by `mono-sync ca` on the server";
pub(super) const IMPORT: &str = "Import…";
pub(super) const SERVER_ID: &str = "sync-server";
pub(super) const CA_OK: &str = "CA for mTLS";
pub(super) const CA_BAD: &str = "not usable";
pub(super) const UNCONSTRAINED: &str = "CA without name constraints — checked on first connection";
pub(super) const IMPORT_AGAIN: &str = "Import another…";
pub(super) const UNLOCKED: &str = "unlocked";
pub(super) const LOCKED: &str = "locked";
pub(super) const NOT_SET_UP: &str = "not set up";
pub(super) const LOG_NOTE: &str = "encrypted here; syncs only to your own devices";
pub(super) const INVITE: &str = "Invite…";
pub(super) const REVOKE: &str = "Revoke";
pub(super) const REVOKE_AGAIN: &str = "Revoke? Press again";
pub(super) const COPY: &str = "Copy";
pub(super) const SHOWN_ONCE: &str = "for this user and tenant; shown once";
pub(super) const THIS: &str = "this device";
pub(super) const KEY: &str = "Key";
pub(super) const NOT_USABLE: &str = "Not usable";
pub(super) const UNLOCK: &str = "Unlock";
pub(super) const PHRASE_NOTE: &str = "asked once per start; never stored";
pub(super) const NO_KEY: &str =
    "no usable SSH key; this device works without other devices' history";
pub(super) const UNLINK_ASK: &str = "Unlink…";
pub(super) const UNLINK: &str = "Unlink";
pub(super) const CANCEL: &str = "Cancel";
pub(super) const UNLINK_KEEPS: &str = "Sessions, memory and notes stay on this device.";
pub(super) const UNLINK_AGAIN: &str = "Linking again needs a new join code.";
pub(super) const PHRASE_ID: &str = "sync-passphrase";
pub(super) const LABEL_EM: f32 = 11.0;
pub(in crate::views::settings) const FIELD_EM: f32 = 26.0;

impl SyncView {
    pub(crate) fn view(&self, l: Look) -> Element<'_, Msg> {
        let mut col = column![].spacing(theme::MAX_PAD);
        if let Some(name) = &self.profile {
            col = col.push(row_of(
                l,
                PROFILE,
                kit::chip::knob_still(
                    l,
                    kit::chip::Size::Chip,
                    Ui::UserCircle,
                    name.clone(),
                    l.ink(),
                ),
                Some(note(l, PROFILE_NOTE, l.ink_muted())),
            ));
        }
        if let Some((text, error)) = &self.notice {
            let tone = if *error { theme::ERROR } else { l.ink_muted() };
            col = col.push(note(l, text, tone));
        }
        let snap = match &self.snap {
            None => return col.push(note(l, "reading…", l.ink_faint())).into(),
            Some(Err(e)) => return col.push(note(l, e, theme::ERROR)).into(),
            Some(Ok(s)) => s.as_ref(),
        };
        if snap.enrolled {
            col = col.push(self.service(l, snap));
        }
        col = col.push(self.server_block(l, snap));
        col = col.push(self.device(l, snap));
        col = col.push(self.log_block(l, snap));
        if snap.enrolled {
            col = col.push(self.tenants(l, snap));
        }
        col.width(Length::Fill).into()
    }

    fn service(&self, l: Look, s: &Snap) -> Element<'_, Msg> {
        let mut col = column![head(l, SERVICE)].spacing(4);
        let Some(st) = &s.status else {
            return col.into();
        };
        let control: Element<'_, Msg> = if st.running {
            row![
                kit::chip::tag_mini(l, RUNNING, theme::ADDED),
                mono(l, service_line(st), l.ink_muted())
            ]
            .spacing(6)
            .align_y(Vertical::Center)
            .into()
        } else {
            row![
                kit::chip::tag_mini(l, NOT_RUNNING, theme::WARNING),
                kit::button::secondary(l, START, (!self.busy).then_some(Msg::Start)),
            ]
            .spacing(6)
            .align_y(Vertical::Center)
            .into()
        };
        let why = (!st.running).then(|| note(l, WAIT_NOTE, l.ink_muted()));
        col = col.push(row_of(l, "Sync service", control, why));
        let title = |s: &str| {
            self.titles
                .get(s)
                .cloned()
                .unwrap_or_else(|| s.chars().take(8).collect())
        };
        let leases = column(st.leases.iter().map(|lease| {
            let (t, tone) = lease_line(l, lease, &title);
            mono(l, t, tone)
        }));
        if !st.leases.is_empty() {
            col = col.push(row_of(l, "Leases", leases, None));
        }
        if let Some(e) = &st.last_error {
            col = col.push(row_of(
                l,
                "Last error",
                mono(l, e.clone(), theme::ERROR),
                None,
            ));
        }
        col.into()
    }

    fn server_block(&self, l: Look, s: &Snap) -> Element<'_, Msg> {
        let mut col = column![head(l, SERVER)].spacing(4);
        if let Some(addr) = &s.addr {
            col = col.push(row_of(
                l,
                "Server URL",
                mono(l, addr.clone(), l.ink()),
                Some(note(
                    l,
                    "mTLS with this device's certificate",
                    l.ink_muted(),
                )),
            ));
            if let Some(st) = &s.status {
                let conn = match (&st.last_error, &st.last_push_at) {
                    (Some(e), _) => (format!("error · {e}"), theme::ERROR),
                    (None, Some(at)) => (
                        format!("connected · last sync {} · queue {}", hhmm(at), st.queued),
                        l.ink(),
                    ),
                    (None, None) => (format!("queue {}", st.queued), l.ink_muted()),
                };
                col = col.push(row_of(l, "Connection", mono(l, conn.0, conn.1), None));
            }
            return col.into();
        }
        col = col.push(row_of(
            l,
            "Server URL",
            container(kit::input::input_mono(
                l,
                SERVER_ID,
                "https://sync.example:8443",
                &self.server,
                Msg::Server,
                None,
            ))
            .width(FIELD_EM * l.ui),
            Some(note(
                l,
                "mTLS with this device's certificate",
                l.ink_muted(),
            )),
        ));
        col.push(self.ca_row(l)).into()
    }

    pub(super) fn ca_ready(&self) -> bool {
        !self.ca.trim().is_empty() && self.ca_info.as_ref().is_some_and(CertInfo::usable)
    }

    fn ca_row(&self, l: Look) -> Element<'_, Msg> {
        let Some(info) = &self.ca_info else {
            return row_of(
                l,
                "Server CA",
                kit::button::secondary(l, IMPORT, Some(Msg::Import)),
                Some(note(l, CA_NOTE, l.ink_muted())),
            );
        };
        let ok = info.usable();
        let tone = if ok { theme::ADDED } else { theme::FAILED };
        let chip = kit::chip::tag_mini(l, if ok { CA_OK } else { CA_BAD }, tone);
        let mut body = column![
            row![chip, note(l, &subject_of(info), l.ink_muted())]
                .spacing(6)
                .align_y(Vertical::Center)
        ]
        .spacing(2);
        let (names, open) = names_of(info, &self.server);
        for (k, v) in names {
            body = body.push(kv(l, k, v, l.ink_strong()));
        }
        let late = info
            .problems
            .iter()
            .any(|p| p == mono_sync::cert::EXPIRED || p == mono_sync::cert::NOT_YET);
        body = body.push(kv(
            l,
            "Valid",
            valid_line(info),
            if late { theme::FAILED } else { l.ink_strong() },
        ));
        let fp = info
            .fingerprint_sha256
            .strip_prefix("SHA256:")
            .unwrap_or(&info.fingerprint_sha256);
        body = body.push(kv(l, "SHA256", fp.to_owned(), l.ink_strong()));
        if open {
            body = body.push(note(l, UNCONSTRAINED, l.ink_muted()));
        }
        for p in &info.problems {
            body = body.push(note(l, p, theme::FAILED));
        }
        let card = kit::card::lined(l, tone, body);
        let again = kit::button::ghost(l, IMPORT_AGAIN, Some(Msg::Import));
        row_of(
            l,
            "Server CA",
            column![container(card).width(FIELD_EM * l.ui), again].spacing(4),
            None,
        )
    }

    fn device(&self, l: Look, s: &Snap) -> Element<'_, Msg> {
        let mut col = column![head(l, THIS_DEVICE)].spacing(4);
        let cert: Element<'_, Msg> = if s.enrolled {
            row![
                kit::chip::tag_mini(l, ENROLLED, theme::ADDED),
                mono(
                    l,
                    format!(
                        "{} · {}",
                        s.device.clone().unwrap_or_default(),
                        s.user.clone().unwrap_or_default()
                    ),
                    l.ink()
                ),
            ]
            .push((!self.unlinking).then(|| {
                kit::button::secondary(l, UNLINK_ASK, (!self.busy).then_some(Msg::UnlinkAsk(true)))
            }))
            .spacing(6)
            .align_y(Vertical::Center)
            .into()
        } else {
            kit::chip::tag_mini(l, NOT_ENROLLED, l.ink_muted())
        };
        col = col.push(row_of(l, "Certificate", cert, None));
        if s.enrolled && self.unlinking {
            col = col.push(self.unlink_card(l, s));
        }
        let ready = !self.busy
            && !self.code.trim().is_empty()
            && (s.enrolled || (!self.server.trim().is_empty() && self.ca_ready()));
        let word = if s.enrolled { JOIN } else { ENROLL };
        let control = row![
            field(l, "sync-code", "code from an invite", &self.code, Msg::Code),
            kit::button::secondary(l, word, ready.then_some(Msg::Join)),
        ]
        .spacing(6)
        .align_y(Vertical::Center);
        col.push(row_of(
            l,
            "Join code",
            control,
            Some(note(l, CODE_NOTE, l.ink_muted())),
        ))
        .into()
    }

    fn unlink_card(&self, l: Look, s: &Snap) -> Element<'_, Msg> {
        let host = s.addr.as_deref().map(host_of).unwrap_or_default();
        let whose = self
            .profile
            .as_ref()
            .map_or_else(String::new, |p| format!(" for the {p} profile"));
        let waiting = s.status.as_ref().map_or(0, |st| st.queued);
        let col = column![
            l.text(format!("Unlink this device from {host}?"))
                .color(color(l.ink_strong())),
            note(
                l,
                &format!("Sync stops{whose} and the server revokes this device."),
                l.ink_muted()
            ),
            note(l, UNLINK_KEEPS, l.ink_muted()),
            note(l, UNLINK_AGAIN, l.ink_muted()),
        ]
        .push((waiting > 0).then(|| note(l, &waiting_line(waiting), theme::ERROR)))
        .push(
            row![
                kit::button::danger(l, UNLINK, Some(Msg::Unlink)),
                kit::button::ghost(l, CANCEL, Some(Msg::UnlinkAsk(false))),
            ]
            .spacing(6),
        )
        .spacing(4);
        kit::card::card(l, col)
    }

    fn tenants(&self, l: Look, s: &Snap) -> Element<'_, Msg> {
        let mut col = column![head(l, TENANTS)].spacing(6);
        let all: Vec<String> = s.personal().into_iter().chain(s.teams()).collect();
        for t in all {
            col = col.push(self.tenant(l, s, &t));
        }
        col.into()
    }

    fn tenant(&self, l: Look, s: &Snap, t: &str) -> Element<'_, Msg> {
        let badge = Badge::of(t);
        let got = self.members.get(t);
        let admin = got
            .and_then(|r| r.as_ref().ok())
            .and_then(|m| m.members.iter().find(|x| Some(&x.user) == s.user.as_ref()))
            .is_some_and(|me| me.admin);
        let mut head_row = row![share::chip(l, badge)]
            .spacing(6)
            .align_y(Vertical::Center);
        if badge == Badge::Team {
            head_row = head_row.push(l.text(t.to_owned()).color(color(l.ink_strong())));
        }
        let count = got.and_then(|r| r.as_ref().ok()).map(|m| {
            let you = if badge == Badge::MyDevices {
                "you".to_owned()
            } else if admin {
                "admin".to_owned()
            } else {
                "member".to_owned()
            };
            let n = m.members.len();
            let word = if n == 1 { "member" } else { "members" };
            format!("{you} · {n} {word}")
        });
        head_row = head_row.push(note(l, &count.unwrap_or_default(), l.ink_muted()));
        head_row = head_row.push(space().width(Length::Fill));
        if admin && badge == Badge::Team {
            head_row = head_row.push(kit::button::ghost(
                l,
                INVITE,
                (!self.busy).then(|| Msg::InviteOpen(t.to_owned())),
            ));
        }
        let mut col = column![head_row].spacing(4);
        match got {
            None => col = col.push(note(l, "reading members…", l.ink_faint())),
            Some(Err(e)) => col = col.push(note(l, e, theme::ERROR)),
            Some(Ok(m)) => {
                for member in &m.members {
                    if badge == Badge::Team {
                        col = col.push(note(l, &member.user, l.ink_muted()));
                    }
                    for d in &member.devices {
                        col = col.push(self.device_row(
                            l,
                            (s, t),
                            (d, admin || badge == Badge::MyDevices),
                        ));
                    }
                }
            }
        }
        if let Some(i) = self.invite.as_ref().filter(|i| i.tenant == t) {
            col = col.push(self.invite_card(l, i));
        }
        kit::card::card(l, col)
    }

    fn device_row(
        &self,
        l: Look,
        (s, t): (&Snap, &str),
        (d, may): (&mono_sync::proto::MemberDevice, bool),
    ) -> Element<'_, Msg> {
        let me = s.device.as_deref() == Some(d.id.as_str());
        let mut r = row![
            ui::bare(Ui::Laptop, l.icon_sm()).color(color(l.ink_muted())),
            mono(l, d.id.clone(), l.ink()),
        ]
        .spacing(6)
        .align_y(Vertical::Center);
        let state = if me {
            Some(THIS)
        } else if d.revoked {
            Some("revoked")
        } else if d.banned {
            Some("removed from the tenant")
        } else {
            None
        };
        if let Some(w) = state {
            r = r.push(note(l, w, l.ink_muted()));
        }
        r = r.push(space().width(Length::Fill));
        if may && !me && !d.revoked && !d.banned {
            let key = (t.to_owned(), d.id.clone());
            let word = if self.confirm.as_ref() == Some(&key) {
                REVOKE_AGAIN
            } else {
                REVOKE
            };
            r = r.push(kit::button::ghost(
                l,
                word,
                (!self.busy).then(|| Msg::Revoke(t.to_owned(), d.id.clone())),
            ));
        }
        r.into()
    }

    fn invite_card<'a>(&'a self, l: Look, i: &'a Invite) -> Element<'a, Msg> {
        let mut col = column![row_of(
            l,
            "User",
            row![
                field(l, "sync-invite-user", "user", &i.user, Msg::InviteUser),
                kit::button::secondary(
                    l,
                    "Create code",
                    (!self.busy && !i.user.trim().is_empty()).then_some(Msg::InviteSend)
                ),
            ]
            .spacing(6)
            .align_y(Vertical::Center),
            None,
        )]
        .spacing(4);
        match &i.got {
            None => {}
            Some(Err(e)) => col = col.push(note(l, e, theme::ERROR)),
            Some(Ok((code, until))) => {
                col = col.push(row_of(
                    l,
                    "Join code",
                    row![
                        mono(l, code.clone(), l.ink_strong()),
                        kit::button::ghost(l, COPY, Some(Msg::Copy(code.clone()))),
                    ]
                    .spacing(6)
                    .align_y(Vertical::Center),
                    Some(note(
                        l,
                        &format!("{SHOWN_ONCE}; valid until {}", hhmm(until)),
                        l.ink_muted(),
                    )),
                ));
            }
        }
        kit::card::card(l, col)
    }

    fn log_block(&self, l: Look, s: &Snap) -> Element<'_, Msg> {
        let mut col = column![head(l, PERSONAL_LOG)].spacing(4);
        let state = log_of(s.status.as_ref());
        let chip = match &state {
            Log::NotSetUp => kit::chip::tag_mini(l, NOT_SET_UP, l.ink_muted()),
            Log::Ready => kit::chip::tag_mini(l, UNLOCKED, theme::ADDED),
            Log::Locked(_) => kit::chip::tag_mini(l, LOCKED, theme::WARNING),
        };
        col = col.push(row_of(
            l,
            "State",
            chip,
            Some(note(l, LOG_NOTE, l.ink_muted())),
        ));
        let keys = match &s.keys {
            Some(Ok(k)) => k,
            Some(Err(e)) => {
                col = col.push(row_of(l, KEY, note(l, &e.to_string(), l.ink_muted()), None));
                if let Log::Locked(why) = state {
                    col = col.push(not_usable(l, why));
                }
                return col.into();
            }
            None => {
                if let Log::Locked(why) = state {
                    col = col.push(not_usable(l, why));
                }
                return col.into();
            }
        };
        let open = matches!(state, Log::Ready);
        let key: Element<'_, Msg> = match (open, in_use(keys), asks_phrase(keys)) {
            (true, Some(k), _) => row![
                ui::bare(Ui::Key, l.icon_sm()).color(color(l.ink_muted())),
                mono(l, key_line(k), l.ink()),
            ]
            .spacing(6)
            .align_y(Vertical::Center)
            .into(),
            (false, _, Some(k)) => {
                return col
                    .push(self.phrase_row(l, k))
                    .push(refusals(l, keys))
                    .into();
            }
            (false, Some(k), None) => mono(l, key_line(k), l.ink()),
            _ => note(l, NO_KEY, l.ink_muted()),
        };
        col.push(row_of(l, KEY, key, None))
            .push(refusals(l, keys))
            .into()
    }

    fn phrase_row(&self, l: Look, k: &KeyView) -> Element<'_, Msg> {
        let go =
            (!self.busy && !self.phrase.is_empty()).then(|| Msg::Unlock(k.fingerprint.clone()));
        let hint = format!("passphrase for {}", k.name);
        let mut input = kit::input::field(l, &hint, self.phrase.0.as_str(), |t| {
            Msg::Phrase(Masked::new(t))
        })
        .id(PHRASE_ID)
        .secure(true);
        if let Some(m) = go.clone() {
            input = input.on_submit(m);
        }
        let control = row![
            container(input)
                .width(Length::Fill)
                .height(l.ctrl())
                .center_y(l.ctrl()),
            kit::button::secondary(l, UNLOCK, go),
        ]
        .spacing(theme::MAX_PAD)
        .align_y(Vertical::Center);
        row_of(
            l,
            KEY,
            container(control).width(FIELD_EM * l.ui),
            Some(note(l, PHRASE_NOTE, l.ink_muted())),
        )
    }
}

pub(super) fn waiting_line(n: usize) -> String {
    let (what, it) = if n == 1 {
        ("1 record is".to_owned(), "it")
    } else {
        (format!("{n} records are"), "them")
    };
    format!(
        "{what} not sent yet; if the server does not take {it} now, other devices never get {it}."
    )
}

pub(super) fn key_line(k: &KeyView) -> String {
    let algo = k.algorithm.strip_prefix("ssh-").unwrap_or(&k.algorithm);
    let algo = algo.split('-').next().unwrap_or(algo).to_uppercase();
    let fp = k
        .fingerprint
        .strip_prefix("SHA256:")
        .unwrap_or(&k.fingerprint);
    let chars: Vec<char> = fp.chars().collect();
    let short = if chars.len() > 8 {
        let head: String = chars[..4].iter().collect();
        let tail: String = chars[chars.len() - 4..].iter().collect();
        format!("{head}…{tail}")
    } else {
        fp.to_owned()
    };
    let from = if k.agent {
        "ssh-agent"
    } else {
        k.name.as_str()
    };
    format!("{from} · {algo} SHA256:{short}")
}

pub(super) fn in_use(k: &Keys) -> Option<&KeyView> {
    let usable = |x: &&KeyView| x.refused.is_none();
    k.keys
        .iter()
        .filter(usable)
        .find(|x| x.unlocked)
        .or_else(|| {
            k.keys
                .iter()
                .filter(usable)
                .find(|x| x.agent || !x.passphrase)
        })
}

pub(super) fn asks_phrase(k: &Keys) -> Option<&KeyView> {
    k.keys
        .iter()
        .find(|x| x.refused.is_none() && x.passphrase && !x.unlocked && !x.agent)
}

pub(super) fn refused_lines(k: &Keys) -> Vec<String> {
    k.keys
        .iter()
        .filter_map(|x| Some(format!("{} · {}", x.name, x.refused.as_deref()?)))
        .collect()
}

pub(super) fn service_line(s: &Status) -> String {
    let mut parts = Vec::new();
    if let Some(pid) = s.pid.filter(|_| s.running) {
        parts.push(format!("pid {pid}"));
    }
    parts.push(format!("queue {}", s.queued));
    if let Some(at) = &s.last_push_at {
        parts.push(format!("last push {}", hhmm(at)));
    }
    parts.join(" · ")
}

pub(super) fn lease_line(l: Look, lease: &Live, title: &dyn Fn(&str) -> String) -> (String, u32) {
    let name = title(&lease.session);
    match (&lease.problem, lease.ended) {
        (Some(why), _) => (format!("{name} · lost: {why}"), theme::WARNING),
        (None, true) => (format!("{name} · ended"), l.ink_muted()),
        (None, false) => {
            let renewed = lease
                .expires_at
                .as_deref()
                .map_or_else(String::new, |at| format!(" · until {}", hhmm(at)));
            (format!("{name} · live here{renewed}"), l.ink())
        }
    }
}

pub(super) fn not_usable<'a>(l: Look, why: Vec<String>) -> Element<'a, Msg> {
    let lines = column(why.into_iter().map(|w| mono(l, w, l.ink())));
    row_of(l, NOT_USABLE, lines, None)
}

pub(super) fn refusals<'a>(l: Look, k: &Keys) -> Option<Element<'a, Msg>> {
    let lines = refused_lines(k);
    (!lines.is_empty()).then(|| not_usable(l, lines))
}

pub(super) fn kv<'a, M: 'a>(l: Look, k: &str, v: String, tone: u32) -> Element<'a, M> {
    row![
        l.text(k.to_owned())
            .size(l.meta())
            .color(color(l.ink_muted()))
            .width(8.0 * l.meta()),
        mono(l, v, tone),
    ]
    .spacing(6)
    .into()
}

pub(in crate::views::settings) fn head<'a, M: 'a>(l: Look, t: &str) -> Element<'a, M> {
    kit::section::label_text(l, t.to_owned()).into()
}

pub(in crate::views::settings) fn note<'a, M: 'a>(l: Look, t: &str, tone: u32) -> Element<'a, M> {
    l.text(t.to_owned())
        .size(l.meta())
        .color(color(tone))
        .wrapping(Wrapping::WordOrGlyph)
        .into()
}

pub(super) fn mono<'a, M: 'a>(l: Look, t: String, tone: u32) -> Element<'a, M> {
    l.text(t)
        .size(l.meta())
        .font(theme::mono_font())
        .color(color(tone))
        .wrapping(Wrapping::WordOrGlyph)
        .into()
}

pub(super) fn field<'a>(
    l: Look,
    id: &'static str,
    hint: &str,
    value: &str,
    on: impl Fn(String) -> Msg + 'a,
) -> Element<'a, Msg> {
    container(kit::input::input(l, id, None, hint, value, on))
        .width(FIELD_EM * l.ui)
        .into()
}

pub(in crate::views::settings) fn row_of<'a, M: 'a>(
    l: Look,
    label: &str,
    control: impl Into<Element<'a, M>>,
    under: Option<Element<'a, M>>,
) -> Element<'a, M> {
    let right = column![control.into()]
        .push(under)
        .spacing(2)
        .width(Length::Fill);
    row![
        l.text(label.to_owned())
            .color(color(l.ink()))
            .width(LABEL_EM * l.ui)
            .wrapping(Wrapping::None),
        right,
    ]
    .spacing(theme::MAX_PAD)
    .into()
}
