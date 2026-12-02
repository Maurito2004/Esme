//! Multimedia (SMTC) y letras con manejo sin retención de carátulas en RAM y canal diferido (Fase 7).

use crate::*;

impl App {
    // ---------- Multimedia y letras ----------

    pub(crate) fn on_media(&mut self) {
        DBG_MEDIA.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // Extraemos la carátula cruda una sola vez con `.take()` para nunca retener buffers PNG/JPG en RAM.
        let (mut info, fresh_thumb) = {
            let mut guard = self.media_shared.lock().unwrap();
            // Sin renderer todavía, la dejamos en el estado compartido para tomarla después.
            let thumb = if self.renderer.is_some() { guard.as_mut().and_then(|m| m.thumb.take()) } else { None };
            let meta = guard.as_ref().map(|m| MediaInfo {
                title: m.title.clone(),
                artist: m.artist.clone(),
                album: m.album.clone(),
                playing: m.playing,
                position: m.position,
                stamp: m.stamp,
                duration: m.duration,
                thumb: None,
                thumb_id: m.thumb_id,
                can_prev: m.can_prev,
                can_next: m.can_next,
                can_seek: m.can_seek,
            });
            (meta, thumb)
        };
        let thumb_id = info.as_ref().map(|m| m.thumb_id).unwrap_or(0);
        let got_art = fresh_thumb.is_some();
        if let Some(r) = self.renderer.as_mut() {
            r.set_art(thumb_id, fresh_thumb);
        }
        // Decodificar una carátula nueva infla la memoria: con el notch cerrado la devolvemos
        // a Windows a los 15 s (como después de cerrar el panel).
        if got_art && !self.want_expanded() {
            self.schedule_trim();
        }
        self.apply_seek_hold(&mut info);
        // Si solo cambió la posición y el notch está contraído, no hay nada que redibujar.
        let looks = |m: &Option<MediaInfo>| {
            m.as_ref().map(|m| (m.title.clone(), m.artist.clone(), m.playing, m.thumb_id, m.can_prev, m.can_next, m.duration > 0.5))
        };
        if looks(&info) == looks(&self.media) && !self.want_expanded() {
            self.media = info.take();
            if self.lyrics_on {
                let before = self.lyric_current;
                self.schedule_lyric();
                if before != self.lyric_current {
                    self.refresh();
                }
            }
            return;
        }
        let key = info.as_ref().map(|m| format!("{}\u{1}{}", m.title, m.artist)).unwrap_or_default();
        let track_changed = key != self.lyrics_key;
        self.media = info;
        if track_changed {
            self.lyrics_key = key;
            self.lyrics = None;
            self.lyric_current = None;
            self.lyric_scroll = Spring::new(0.0, 220.0, 0.0).with_eps(0.002);
            if self.lyrics_on && self.has_media() {
                self.fetch_lyrics();
            }
        }
        if !self.has_media() {
            self.lyrics_on = false;
        }
        self.retarget();
        self.refresh();
    }

    /// Adelanta o retrocede a `secs`. La barra se desliza (resorte) desde donde estaba y la
    /// posición nueva se mantiene aunque la app no la informe: Chrome, Brave y Edge (YouTube)
    /// cumplen el salto pero no actualizan la línea de tiempo, y la barra se quedaba donde estaba.
    pub(crate) fn seek_to(&mut self, secs: f64) {
        let Some(m) = self.media.as_mut() else { return };
        if !m.can_seek || m.duration <= 0.0 {
            return;
        }
        let secs = secs.clamp(0.0, m.duration);
        let old = m.position_now();
        let now = media::now_filetime();
        // Segundo salto seguido: lo que informa la app sigue siendo lo de antes del primero.
        let (base_pos, base_stamp) = match &self.seek_hold {
            Some(h) => (h.base_pos, h.base_stamp),
            None => (m.position, m.stamp),
        };
        self.seek_hold = Some(SeekHold {
            pos: secs,
            stamp: now,
            base_pos,
            base_stamp,
            track: format!("{}\u{1}{}", m.title, m.artist),
        });
        m.position = secs;
        m.stamp = now;
        let dur = m.duration;
        let was = self.is_animating();
        // Desfase = vieja − nueva (en fracción de la barra), y el resorte lo lleva a 0.
        self.seek_anim.value += ((old - secs) / dur) as f32;
        self.seek_anim.value = self.seek_anim.value.clamp(-1.0, 1.0);
        self.seek_anim.set_target(0.0);
        if !was {
            self.last_tick = self.now();
        }
        let _ = self.media_tx.send(Cmd::Seek(secs));
        // Letras sincronizadas: la línea actual sigue al salto.
        self.schedule_lyric();
        self.refresh();
    }

    /// Mientras la app siga informando lo mismo que antes del salto, usamos la posición pedida.
    pub(crate) fn apply_seek_hold(&mut self, info: &mut Option<MediaInfo>) {
        let Some(h) = self.seek_hold.as_mut() else { return };
        let Some(m) = info.as_mut() else {
            self.seek_hold = None;
            return;
        };
        let same_track = format!("{}\u{1}{}", m.title, m.artist) == h.track;
        // Algunas apps no dan la hora de su último aviso (llega "ahora" en cada lectura): por
        // eso alcanza con que la posición informada siga igual para saber que no se enteró.
        let stale = (m.position - h.base_pos).abs() < 0.05 && (m.stamp == h.base_stamp || m.stamp > h.stamp);
        if !same_track || !stale {
            self.seek_hold = None; // la app ya informó algo nuevo: le creemos a ella
            return;
        }
        // Pausa / reanudación sin línea de tiempo nueva: rebasamos la posición retenida.
        let was_playing = self.media.as_ref().map(|p| p.playing).unwrap_or(m.playing);
        if was_playing != m.playing {
            let now = media::now_filetime();
            if was_playing {
                h.pos += ((now - h.stamp) as f64 / 1e7).max(0.0);
            }
            h.stamp = now;
            if m.duration > 0.0 {
                h.pos = h.pos.clamp(0.0, m.duration);
            }
        }
        m.position = h.pos;
        m.stamp = h.stamp;
    }

    pub(crate) fn fetch_lyrics(&mut self) {
        let Some(m) = self.media.as_ref() else { return };
        let (title, artist, album, duration) = (m.title.clone(), m.artist.clone(), m.album.clone(), m.duration);
        self.lyrics_req += 1;
        let id = self.lyrics_req;
        self.lyrics = Some(Lyrics::Loading);
        let shared = self.lyrics_shared.get_or_insert_with(|| Arc::new(Mutex::new(None))).clone();
        let hwnd = self.hwnd.0 as isize;
        std::thread::spawn(move || {
            let result = lyrics::fetch(&title, &artist, &album, duration);
            *shared.lock().unwrap() = Some((id, result));
            unsafe {
                let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_LYRICS, WPARAM(0), LPARAM(0));
            }
        });
    }

    pub(crate) fn on_lyrics(&mut self) {
        let got = self.lyrics_shared.as_ref().and_then(|s| s.lock().unwrap().take());
        if let Some((id, l)) = got {
            if id == self.lyrics_req {
                self.lyrics = Some(l);
                self.lyric_current = None;
                self.retarget();
                self.refresh();
            }
        }
    }
}
