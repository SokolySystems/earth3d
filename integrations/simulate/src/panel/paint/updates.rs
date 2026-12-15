use super::*;

impl Canvas<'_> {
    pub(super) fn actions(&mut self, panel: &ResourcePanel, entry: &Entry, online: bool) -> Draw {
        if entry
            .saved
            .as_ref()
            .is_some_and(|s| s.interest.automatic && Some(s.interest.scope) == panel.tier)
        {
            let message = if !online || !panel.updates.enabled {
                "PAUSED   RECONNECT TO CHECK FOR UPDATES"
            } else if entry.saved.as_ref().is_some_and(|s| s.interest.pending) {
                "AUTOMATIC DOWNLOAD QUEUED"
            } else {
                "CHECKS ON OPEN AND EVERY SIX HOURS"
            };
            return self.text(452., 570., 11., CYAN, message);
        }
        let offered = entry.tiers.iter().any(|t| Some(t.scope) == panel.tier);
        let pending = entry
            .saved
            .as_ref()
            .is_some_and(|s| s.interest.pending && Some(s.interest.scope) == panel.tier);
        if pending
            && !offered
            && let Some(scope) = panel.tier
        {
            self.text(
                452.,
                345.,
                11.,
                AMBER,
                &format!("SAVED REQUEST   {}", label(scope)),
            )?;
        }
        if offered || pending {
            self.button(
                [452., 552., 194., 36.],
                Control::Local,
                GO,
                "USE LOCAL COPY",
            )?;
            if online {
                self.button(
                    [658., 552., 172., 36.],
                    Control::Download,
                    ACTIVE,
                    if pending {
                        "RETRY DOWNLOAD"
                    } else {
                        "DOWNLOAD"
                    },
                )?;
            }
        }
        Ok(())
    }

    pub(super) fn update_control(
        &mut self,
        panel: &ResourcePanel,
        entry: &Entry,
        online: bool,
    ) -> Draw {
        if panel.confirm {
            return Ok(());
        }
        let followed = entry.saved.as_ref().filter(|s| s.interest.automatic);
        let selected = followed.is_some_and(|s| Some(s.interest.scope) == panel.tier);
        let allowed = online && panel.updates.enabled;
        let offered = entry.tiers.iter().any(|t| Some(t.scope) == panel.tier);
        let saved = entry
            .saved
            .as_ref()
            .is_some_and(|s| Some(s.interest.scope) == panel.tier);
        let bounds = [868., 184., 205., 36.];
        if selected || (!allowed && followed.is_some()) {
            self.button(bounds, Control::Follow(false), KEY, "STOP AUTO UPDATES")?;
            let state = if allowed {
                "AUTO UPDATES ON"
            } else {
                "AUTO UPDATES PAUSED"
            };
            self.text(868., 237., 10., CYAN, state)?;
        } else if allowed && (offered || saved) {
            self.button(bounds, Control::Follow(true), GO, "KEEP UPDATED")?;
            self.text(868., 237., 10., MUTED, "DOWNLOAD AND AUTO UPDATE")?;
        }
        Ok(())
    }

    pub(super) fn session_traffic(&mut self, panel: &ResourcePanel) -> Draw {
        let t = panel.traffic;
        let requests = t.releases.requests.saturating_add(t.archives.requests);
        if requests == 0 && t.mirror_requests == 0 {
            return Ok(());
        }
        let http = super::size(t.releases.body_bytes.saturating_add(t.archives.body_bytes));
        let mirror = super::size(t.mirror_bytes.saturating_add(t.rejected_mirror_bytes));
        let saved = super::size(t.saved_metadata_bytes);
        self.text(
            300.,
            664.,
            10.,
            super::MUTED,
            &format!(
                "SESSION   HTTP {http}   GETS {requests}   MIRROR {mirror}   METADATA SAVED {saved}"
            ),
        )
    }

    pub(super) fn active_update(&mut self, region: &str, stopping: bool) -> Draw {
        self.busy = stopping;
        self.button(
            [26., 623., 235., 38.],
            Control::PauseActive,
            KEY,
            if stopping {
                "STOPPING..."
            } else {
                "STOP AUTO UPDATES"
            },
        )?;
        self.text(
            300.,
            642.,
            12.,
            WHITE,
            &format!("UPDATING   {}", title(region, 48)),
        )
    }
}
