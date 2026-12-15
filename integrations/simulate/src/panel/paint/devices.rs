use super::*;
use crate::panel::devices::{Action, Phase, Review};
use earth3d_core::ArtifactKind;

fn layer_name(kind: ArtifactKind) -> &'static str {
    match kind {
        ArtifactKind::Pmtiles => "VECTOR BUILDINGS",
        ArtifactKind::MeshPmtiles => "BUILDING MESH",
        ArtifactKind::TerrainPmtiles => "ELEVATION",
        ArtifactKind::ImageryPmtiles => "AERIAL IMAGERY",
        ArtifactKind::CoverPmtiles => "SURFACE COVER",
        ArtifactKind::IgbpPmtiles => "LAND COVER",
        _ => "OTHER",
    }
}

impl Canvas<'_> {
    fn key(&mut self, rect: [f32; 4], action: Action, fill: Rgba8, text: &str) -> Draw {
        self.button(rect, Control::Device(action), fill, text)
    }

    pub(super) fn device_tab(&mut self, panel: &ResourcePanel) -> Draw {
        if panel.devices.host.is_some() && !panel.entries.is_empty() {
            self.key([457., 20., 154., 36.], Action::Open, KEY, "LOCAL DEVICES")?;
        }
        Ok(())
    }

    pub(super) fn device_screen(&mut self, panel: &ResourcePanel, online: bool) -> Draw {
        let board = &panel.devices;
        let Some(review) = board.review.as_ref() else {
            return Ok(());
        };
        let active = board.live.is_some();
        self.busy = false;
        self.text(26., 39., 22., WHITE, "LOCAL DEVICES")?;
        self.text(298., 39., 14., CYAN, &title(&review.region, 54))?;
        if active {
            self.key(
                [904., 20., 190., 38.],
                Action::Stop,
                Rgba8::rgb(140, 61, 49),
                "STOP SESSION",
            )?;
        } else {
            self.key([904., 20., 190., 38.], Action::Back, KEY, "BACK TO MAPS")?;
        }
        self.rect([26., 78., 1068., 80.], CARD)?;
        self.text(
            48.,
            105.,
            14.,
            CYAN,
            "ONE PAIRED DEVICE   /   LOCAL NETWORK ONLY",
        )?;
        self.text(48.,133.,12.,WHITE,"YOUR LOCAL ADDRESS AND SELECTED MAP MAY BE VISIBLE. NO FLIGHT HISTORY OR PERSONAL FILES.")?;
        if let Some(live) = &board.live {
            self.progress(review, &live.phase)?;
        } else {
            for (x, enabled, name) in [
                (26., false, "SHARE A LAYER"),
                (264., true, "GET FROM DEVICE"),
            ] {
                self.key(
                    [x, 178., 226., 38.],
                    Action::Receive(enabled),
                    if review.receive == enabled {
                        ACTIVE
                    } else {
                        KEY
                    },
                    name,
                )?;
            }
            if review.receive {
                self.receiver(panel, review, online)?;
            } else {
                self.sender(panel, review)?;
            }
        }
        self.text(
            26.,
            642.,
            12.,
            MUTED,
            "PUBLIC SEEDING OFF   /   PUBLIC NETWORKS CAN EXPOSE YOUR IP AND REGION INTERESTS.",
        )?;
        Ok(())
    }

    fn sender(&mut self, panel: &ResourcePanel, review: &Review) -> Draw {
        self.rect([26., 234., 488., 373.], CARD)?;
        self.rect([532., 234., 562., 373.], CARD)?;
        self.text(46., 264., 12., CYAN, "ELIGIBLE INSTALLED LAYERS")?;
        let Some(options) = &review.options else {
            self.text(46., 310., 14., WHITE, "NO INSTALLED MAP")?;
            return self.unavailable("INSTALL A MAP BEFORE SHARING");
        };
        self.text(368., 264., 11., MUTED, &format!("REV {}", options.revision))?;
        if options.layers.is_empty() {
            self.text(46., 310., 15., AMBER, "NO ELIGIBLE LAYERS")?;
            self.text(
                46.,
                347.,
                11.,
                WHITE,
                "CHECK SHARING RIGHTS AND SIGNED BLOCKS.",
            )?;
            return self.unavailable("THIS MAP IS FOR LOCAL USE");
        }
        for (i, layer) in options.layers.iter().enumerate() {
            let y = 289. + i as f32 * 49.;
            let color = if review.selected == i { ACTIVE } else { KEY };
            self.key([46., y, 448., 42.], Action::Layer(i), color, "")?;
            self.text(62., y + 21., 12., WHITE, layer_name(layer.kind))?;
            self.text(366., y + 21., 11., WHITE, &size(layer.bytes))?;
        }
        let Some(layer) = options.layers.get(review.selected) else {
            return Ok(());
        };
        let ready = panel.devices.host.as_ref().is_some_and(|h| h.ready());
        self.limits(review)?;
        self.consent(review, layer.bytes, ready)
    }

    fn limits(&mut self, review: &Review) -> Draw {
        self.text(554., 264., 12., CYAN, "UPLOAD RATE")?;
        self.text(554., 355., 12., CYAN, "STOP AFTER")?;
        for (x, rate, mins) in [(554., 1, 5), (727., 4, 15), (900., 16, 30)] {
            self.key(
                [x, 284., 160., 39.],
                Action::Rate(rate),
                if review.rate == rate { ACTIVE } else { KEY },
                &format!("{rate} MIB/S"),
            )?;
            self.key(
                [x, 375., 160., 39.],
                Action::Minutes(mins),
                if review.minutes == mins { ACTIVE } else { KEY },
                &format!("{mins} MIN"),
            )?;
        }
        Ok(())
    }

    fn consent(&mut self, review: &Review, bytes: u64, ready: bool) -> Draw {
        self.text(
            554.,
            445.,
            12.,
            WHITE,
            &format!("LIMIT {}   /   ENDS ON EXIT OR POWER LOSS", size(bytes)),
        )?;
        if ready {
            let (color, message) = if review.unmetered {
                (GO, "YES   THIS NETWORK IS UNMETERED")
            } else {
                (KEY, "CONFIRM THIS NETWORK IS UNMETERED")
            };
            self.key([554., 469., 506., 38.], Action::Network, color, message)?;
            if review.unmetered {
                self.key([554., 544., 155., 42.], Action::Invite, GO, "DIRECT ONLY")?;
                self.key(
                    [719., 544., 176., 42.],
                    Action::Advertise,
                    KEY,
                    "SHOW ON LAN",
                )?;
                self.text(
                    554.,
                    526.,
                    11.,
                    AMBER,
                    "SHOW ON LAN BROADCASTS YOUR ADDRESS AND TEMPORARY ID.",
                )?;
            }
        } else {
            self.text(
                554.,
                484.,
                11.,
                AMBER,
                "REQUIRES AC POWER AND AN IDLE UNMETERED LAN",
            )?;
        }
        self.key([905., 544., 155., 42.], Action::Back, KEY, "KEEP PRIVATE")
    }

    fn unavailable(&mut self, reason: &str) -> Draw {
        self.text(554., 265., 12., CYAN, "SHARING OFF")?;
        self.text(554., 310., 14., WHITE, reason)?;
        self.text(
            554.,
            348.,
            12.,
            MUTED,
            "SUBSCRIPTIONS AND OFFLINE PLAY STILL WORK.",
        )?;
        self.text(554., 381., 12., MUTED, "NO PORT OPENED. NOTHING UPLOADED.")?;
        self.key([554., 536., 238., 44.], Action::Back, KEY, "BACK TO MAPS")
    }

    fn receiver(&mut self, panel: &ResourcePanel, review: &Review, online: bool) -> Draw {
        self.rect([26., 234., 1068., 373.], CARD)?;
        let selected = panel
            .entries
            .get(panel.selected)
            .filter(|(id, _)| id == &review.region)
            .and_then(|(_, e)| e.saved.as_ref());
        self.text(49., 269., 12., CYAN, "INSTALL SAVED LAYERS")?;
        let Some(saved) = selected else {
            return self.text(
                49.,
                320.,
                14.,
                WHITE,
                "CHOOSE A LAYER SET AND SAVE IT WITH USE LOCAL COPY FIRST.",
            );
        };
        self.text(49., 308., 16., WHITE, label(saved.interest.scope))?;
        if !online {
            return self.text(
                49.,
                383.,
                13.,
                AMBER,
                "DOWNLOADS PAUSED. A SIGNED PUBLISHER IS REQUIRED.",
            );
        }
        if let Some(results) = review.nearby.as_ref() {
            return self.matches(results);
        }
        if panel
            .devices
            .host
            .as_ref()
            .is_some_and(|h| h.address.is_some())
        {
            self.key([817., 373., 245., 52.], Action::Find, ACTIVE, "FIND ON LAN")?;
            self.text(
                49.,
                444.,
                11.,
                MUTED,
                "FIND LISTENS FOR TEMPORARY INVITATIONS FOR 2 SECONDS. NO AUTOMATIC CONNECTION.",
            )?;
        }
        self.text(
            49.,
            352.,
            12.,
            MUTED,
            "TYPE THE OTHER DEVICE ADDRESS AND PORT   /   EXAMPLE   192.168.1.5   PORT   52341",
        )?;
        self.rect([49., 373., 605., 52.], KEY)?;
        let text = if review.endpoint.is_empty() {
            "ENTER IP THEN A COLON AND PORT".into()
        } else {
            review.endpoint.replace(':', "   PORT   ")
        };
        self.text(66., 399., 16., WHITE, &text)?;
        self.key([668., 373., 130., 52.], Action::Clear, KEY, "CLEAR")?;
        self.text(
            49.,
            470.,
            12.,
            WHITE,
            "AFTER CONFIRMATION THE PUBLISHER PROVIDES SIGNED METADATA AND ANY MISSING BLOCKS.",
        )?;
        self.text(
            49.,
            500.,
            12.,
            MUTED,
            "NO UPLOAD ACCESS TO YOUR LIBRARY. YOUR ADDRESS IS VISIBLE TO THE SENDER.",
        )?;
        if review.destination().is_some() {
            self.key([49., 539., 248., 42.], Action::Join, GO, "CONNECT")?;
        }
        self.key([310., 539., 248., 42.], Action::Back, KEY, "CANCEL")
    }

    fn matches(&mut self, results: &[crate::lan::Nearby]) -> Draw {
        let prompt = if results.is_empty() {
            "NO INVITATIONS FOUND. ASK THE SENDER TO CHOOSE SHOW ON LAN OR ENTER THE ADDRESS."
        } else if !results.iter().any(crate::lan::Nearby::selectable) {
            "INVITATIONS EXPIRED. CHOOSE SEARCH AGAIN FOR A FRESH LIST."
        } else {
            "SELECT THE ID SHOWN ON THE OTHER SCREEN. RESULTS EXPIRE IN 30 SECONDS."
        };
        self.text(49., 345., 12., AMBER, prompt)?;
        for (i, candidate) in results.iter().enumerate() {
            if !candidate.selectable() {
                continue;
            }
            let x = 49. + (i % 2) as f32 * 516.;
            let y = 367. + (i / 2) as f32 * 54.;
            let caption = format!(
                "PAIR   {}   /   {}",
                candidate.code(),
                candidate.address().ip()
            );
            self.key([x, y, 495., 44.], Action::Pair(i), ACTIVE, &caption)?;
        }
        self.text(
            49.,
            489.,
            12.,
            WHITE,
            "PAIRING REVEALS YOUR IP. CONFIRM BOTH SCREENS BEFORE ANY DOWNLOAD.",
        )?;
        self.text(
            49.,
            513.,
            12.,
            MUTED,
            "SIGNED METADATA AND MISSING BLOCKS COME FROM THE PUBLISHER.",
        )?;
        self.key([49., 539., 230., 42.], Action::Find, KEY, "SEARCH AGAIN")?;
        self.key([293., 539., 230., 42.], Action::Clear, KEY, "ENTER ADDRESS")?;
        self.key([537., 539., 230., 42.], Action::Back, KEY, "CANCEL")
    }

    fn progress(&mut self, review: &Review, phase: &Phase) -> Draw {
        self.rect([26., 184., 1068., 420.], CARD)?;
        let summary = if review.receive {
            "RECEIVE SAVED LAYERS   /   MISSING BLOCKS MAY DOWNLOAD FROM THE PUBLISHER".into()
        } else if let Some(layer) = review
            .options
            .as_ref()
            .and_then(|o| o.layers.get(review.selected))
        {
            format!(
                "{}   /   {}   /   {} MIB/S   /   {} MIN",
                layer_name(layer.kind),
                size(layer.bytes),
                review.rate,
                review.minutes
            )
        } else {
            String::new()
        };
        self.text(52., 217., 13., CYAN, &summary)?;
        self.phase(review, phase)
    }

    fn phase(&mut self, review: &Review, phase: &Phase) -> Draw {
        match phase {
            Phase::Starting => self.text(52., 306., 18., WHITE, "CHECKING DEVICE AND MAP"),
            Phase::Searching(_) => self.text(
                52.,
                312.,
                16.,
                WHITE,
                "LISTENING FOR INVITATIONS ON THIS LAN",
            ),
            Phase::Visible(addr, code) => self.waiting(*addr, Some(code)),
            Phase::Waiting(addr) => self.waiting(*addr, None),
            Phase::Match(code) => {
                self.text(
                    52.,
                    286.,
                    18.,
                    WHITE,
                    "COMPARE ALL EIGHT GROUPS ON BOTH SCREENS",
                )?;
                self.text(52., 359., 24., GREEN, code.fingerprint())?;
                self.text(
                    52.,
                    423.,
                    13.,
                    AMBER,
                    "IF ANY GROUP DIFFERS OR THE DEVICE IS UNFAMILIAR CHOOSE DECLINE.",
                )?;
                let accept = if review.receive {
                    "MATCH AND DOWNLOAD"
                } else {
                    "MATCH AND SHARE"
                };
                self.key([52., 510., 300., 52.], Action::Approve, GO, accept)?;
                self.key([370., 510., 300., 52.], Action::Stop, KEY, "DECLINE")
            }
            Phase::Confirmed => self.text(
                52.,
                312.,
                16.,
                WHITE,
                "WAITING FOR PEER OR VERIFIED TRANSFER",
            ),
            Phase::Serving(n) => {
                self.text(52., 296., 18., GREEN, "SHARING WITH ONE PAIRED DEVICE")?;
                self.text(52., 359., 22., WHITE, &format!("{} SENT", size(*n)))?;
                self.key([52., 510., 300., 52.], Action::Stop, KEY, "STOP SHARING")
            }
            Phase::Stopping => self.text(52., 312., 16., AMBER, "CLOSING LOCAL CONNECTION"),
        }
    }

    fn waiting(&mut self, addr: std::net::SocketAddr, code: Option<&str>) -> Draw {
        if let Some(code) = code {
            self.text(
                52.,
                285.,
                16.,
                WHITE,
                "ON THE RECEIVER CHOOSE FIND ON LAN AND SELECT THIS ID",
            )?;
            self.text(52., 354., 32., GREEN, code)?;
            self.text(
                52.,
                419.,
                13.,
                MUTED,
                &format!("LOCAL ADDRESS   {}   PORT   {}", addr.ip(), addr.port()),
            )?;
            self.text(
                52.,
                475.,
                13.,
                AMBER,
                "VISIBLE FOR UP TO 90 SECONDS. BOTH OWNERS MUST CONFIRM BEFORE SHARING.",
            )
        } else {
            self.text(
                52.,
                291.,
                16.,
                WHITE,
                "ENTER THIS ADDRESS ON THE RECEIVING DEVICE",
            )?;
            self.text(
                52.,
                366.,
                27.,
                GREEN,
                &format!("{}   PORT   {}", addr.ip(), addr.port()),
            )?;
            self.text(
                52.,
                463.,
                13.,
                MUTED,
                "INVITATION EXPIRES IN 90 SECONDS. NO MAP DATA SENT BEFORE CONFIRMATION.",
            )
        }
    }
}
