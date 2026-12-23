/*
  MyWhisper floating button for the web. Markup, icons, timings and bar motion
  follow the Android app (OverlayService.kt, BarsView.kt BloomBars,
  BubbleAppearance.kt, res/drawable/ic_float_*.xml).

  const f = MwFloat.mount(el, { dock: 'right' });
  Static:   f.setState('idle' | 'xs' | 'small' | 'dot' | 'recording' | 'hold' | 'processing')
  Animated: f.show() f.hide() f.shrink('small' | 'dot' | 'full')
            f.tap() f.finish() f.cancel() f.done()            (tap to record)
            f.holdStart() f.holdTo(dy) f.release()           (hold; dy in dp, negative = up)
            f.dragStart() f.dragTo(dx, dy) f.dragEnd()       (drag to snooze; dp from start)
            f.hint(true|false)                                (first-run move hint)
  Bars:     f.pushLevel(0..1) f.playLevels(levels, fps, loop) f.setBars(heights)
  Each animated call returns a Promise that resolves when its motion ends.
*/
(function () {
  // App mark (assets/icons/symbolic.svg), framed like the 24dp ic_stat_sync status icon.
  var MARK = '<svg viewBox="108.6 89.4 1036.8 1036.8" aria-hidden="true"><g fill="currentColor">' +
    '<rect x="195" y="532" width="124" height="195" rx="62"/><rect x="350" y="430" width="137" height="384" rx="68.5"/>' +
    '<rect x="766" y="430" width="137" height="384" rx="68.5"/><rect x="934" y="532" width="124" height="195" rx="62"/>' +
    '<path d="M634 273.5Q625 273 616 274Q607 275 597 278Q587 281 579 285Q571 289 564 294Q557 299 550.5 305.5Q544 312 540 317.5Q536 323 532.5 329.5Q529 336 526 345.5Q523 355 522 362Q521 369 521 562Q521 755 522.5 764Q524 773 528.5 783.5Q533 794 538 801Q543 808 550 814.5Q557 821 562.5 824.5Q568 828 576.5 831.5Q585 835 591 836.5Q597 838 611.5 839.5Q626 841 631 842.5Q636 844 643 848Q650 852 654.5 857Q659 862 661.5 868.5Q664 875 664 882.5Q664 890 661.5 898Q659 906 650 922Q641 938 641.5 943Q642 948 644 949.5Q646 951 649 951.5Q652 952 668 942Q684 932 694.5 923Q705 914 710 908Q715 902 719 895Q723 888 726.5 875.5Q730 863 730.5 618.5Q731 374 729.5 363Q728 352 725 343Q722 334 716 324Q710 314 702 305.5Q694 297 687 292Q680 287 671.5 283Q663 279 653 276.5Q643 274 634 273.5Z"/></g></svg>';
  // ic_float_processing.xml: three dots light up in turn (1.2s cycle, 200ms stagger).
  var DOTS = '<svg class="mw-dots" viewBox="0 0 24 24" aria-hidden="true"><circle cx="4" cy="12" r="2"/><circle cx="12" cy="12" r="2"/><circle cx="20" cy="12" r="2"/></svg>';
  // ic_float_finish.xml / ic_float_cancel.xml / ic_float_lock.xml / ic_float_snooze.xml / ic_hint_arrow.xml
  var CHECK = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M5 12l5 5L20 7" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"/></svg>';
  var CROSS = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M6 6l12 12M18 6L6 18" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"/></svg>';
  // android.R.drawable.ic_menu_close_clear_cancel: longer grey strokes than ic_float_cancel.
  var STOP = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 4l16 16M20 4L4 20" fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="round"/></svg>';
  var LOCK = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M7 10V7a5 5 0 0 1 10 0v3M5 10h14v11H5z" fill="none" stroke="currentColor" stroke-width="2"/><path d="M11 14h2v4h-2z" fill="currentColor"/></svg>';
  var SNOOZE = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M5 5L2 8M19 5l3 3M12 7a7 7 0 1 0 0 14a7 7 0 1 0 0-14M9 11h6l-6 6h6" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/></svg>';
  var ARROW = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 4v15M6 13l6 6 6-6" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"/></svg>';

  // BubbleAppearance: diameter and roundness per idle shape.
  var SHAPES = {
    full: function (s) { return { d: s, round: 0 }; },
    xs: function () { return { d: 38 * 0.64, round: 1 }; },
    small: function (s) { return { d: s * 0.64, round: 1 }; },
    dot: function () { return { d: 14, round: 1 }; }
  };
  var DECEL = function (t) { return 1 - (1 - t) * (1 - t); }; // DecelerateInterpolator(1)

  // BloomBars (BarsView.kt): center bloom, mirrored bell, per-pair wobble.
  var COUNT = 11, VOICE_GATE = 0.08, HANGOVER_MS = 220, BELL_SIGMA = 0.32, WOBBLE = 0.16, SETTLED = 0.002;
  function Bloom(seed) {
    var rnd = mulberry(seed || 7);
    this.h = new Float32Array(COUNT);
    this.input = 0; this.level = 0; this.spread = 0; this.clock = 0; this.lastVoice = -1e9;
    this.phases = [];
    for (var i = 0; i < (COUNT + 1) / 2; i++) {
      this.phases.push([rnd() * 2 * Math.PI, rnd() * 2 * Math.PI, 2 + rnd() * 3, 3 + rnd() * 4]);
    }
  }
  function approach(cur, target, perFrame60, dt) { return cur + (target - cur) * (1 - Math.pow(1 - perFrame60, dt * 60)); }
  Bloom.prototype.push = function (v, now) { this.input = Math.min(1, Math.max(0, v)); if (this.input > VOICE_GATE) this.lastVoice = now; };
  Bloom.prototype.step = function (dt, now) {
    this.clock += dt;
    var voice = now - this.lastVoice < HANGOVER_MS;
    this.level = approach(this.level, this.input, this.input > this.level ? 0.55 : 0.18, dt);
    this.spread = approach(this.spread, voice ? 1 : 0, voice ? 0.22 : 0.07, dt);
    var c = (COUNT - 1) / 2, moving = voice || this.spread > SETTLED;
    for (var i = 0; i < COUNT; i++) {
      var d = Math.abs(i - c) / c;
      var reveal = Math.min(1, Math.max(0, (this.spread * 1.25 - d) / 0.25));
      var bell = 0.12 + 0.88 * Math.exp(-(d * d) / (2 * BELL_SIGMA * BELL_SIGMA));
      var p = this.phases[Math.min(i, COUNT - 1 - i)];
      var wobble = 1 - WOBBLE + WOBBLE * (0.5 + 0.25 * Math.sin(this.clock * p[2] + p[0]) + 0.25 * Math.sin(this.clock * p[3] + p[1]));
      this.h[i] = approach(this.h[i], reveal * this.level * bell * wobble, 0.45, dt);
      if (this.h[i] > SETTLED) moving = true;
    }
    return moving;
  };
  // Bars as one vector path with round caps: boxes snap to whole pixels, which made the row shake.
  // `halves` are half lengths without the caps; the lane is 63 units wide and `lane` high.
  function waveSvg(lane) { return '<svg class="mw-wave" viewBox="0 0 63 ' + lane + '" aria-hidden="true"><path fill="none" stroke-width="3" stroke-linecap="round"/></svg>'; }
  function drawWave(path, halves, lane) {
    var d = '';
    for (var i = 0; i < halves.length; i++) d += 'M' + (1.5 + i * 6) + ' ' + (lane / 2 - halves[i]).toFixed(3) + 'v' + (2 * halves[i]).toFixed(3);
    path.setAttribute('d', d);
  }
  function mulberry(a) { return function () { a |= 0; a = a + 0x6D2B79F5 | 0; var t = Math.imul(a ^ a >>> 15, 1 | a); t = t + Math.imul(t ^ t >>> 7, 61 | t) ^ t; return ((t ^ t >>> 14) >>> 0) / 4294967296; }; }

  var reduced = typeof matchMedia === 'function' && matchMedia('(prefers-reduced-motion: reduce)').matches;
  function wait(ms) { return new Promise(function (r) { setTimeout(r, reduced ? 0 : ms); }); }

  function mount(root, opts) {
    opts = opts || {};
    root.classList.add('mw-float');
    root.dataset.dock = opts.dock || root.dataset.dock || 'right';
    root.innerHTML =
      '<span class="mw-hold"><span class="mw-guide up"></span><span class="mw-guide down"></span>' +
      '<span class="mw-lock">' + LOCK + '</span><span class="mw-stop">' + STOP + '</span></span>' +
      '<span class="mw-win"><span class="mw-bubble"><span class="mw-glyph">' + MARK + DOTS + '</span></span></span>' +
      '<span class="mw-pill"><span class="mw-ctl mw-cancel">' + CROSS + '</span>' +
      '<span class="mw-bars">' + waveSvg(24) + '</span>' +
      '<span class="mw-ctl mw-primary"></span></span>' +
      '<span class="mw-snooze">' + SNOOZE + '</span><span class="mw-hint">' + ARROW + '</span>';
    var q = function (s) { return root.querySelector(s); };
    var win = q('.mw-win'), glyph = q('.mw-glyph'), pill = q('.mw-pill'), primary = q('.mw-primary'),
      cancelCtl = q('.mw-cancel'), barsBox = q('.mw-bars'), hold = q('.mw-hold'),
      lock = q('.mw-lock'), stop = q('.mw-stop'), gUp = q('.mw-guide.up'), gDown = q('.mw-guide.down'),
      snooze = q('.mw-snooze'), hintEl = q('.mw-hint');
    var wave = q('.mw-wave path');
    var bloom = new Bloom(7), raf = 0, last = 0, player = 0;
    var vars = { d: 50, round: 0, ox: 0, w: 52, t: 0, x: 0, y: 0 };
    var drag = { on: false, ready: false, armed: false, reveal: 0, fx: 0, fy: 0, tx: 0, ty: 0, raf: 0, last: 0 };
    var unstuck = false, lockArmed = false, cancelArmed = false;
    var holdDelay = opts.holdDelay == null ? 300 : opts.holdDelay;
    var tweens = {};

    function size() { return parseFloat(getComputedStyle(root).getPropertyValue('--mw-size')) || 50; }
    function opacity() { return parseFloat(getComputedStyle(root).getPropertyValue('--mw-opacity')) || 0.65; }
    function setVar(k, v) { vars[k] = v; root.style.setProperty('--' + k, String(v)); }
    // Tween a CSS variable like a ValueAnimator (same duration and interpolator).
    function tween(k, to, ms) {
      if (tweens[k]) tweens[k].cancel();
      var from = vars[k];
      return new Promise(function (resolve) {
        if (reduced || !ms || from === to) { setVar(k, to); resolve(); return; }
        var start = performance.now(), live = true, id = 0;
        tweens[k] = { cancel: function () { live = false; cancelAnimationFrame(id); resolve(); } };
        id = requestAnimationFrame(function step(now) {
          if (!live) return;
          var p = Math.min(1, (now - start) / ms);
          setVar(k, from + (to - from) * DECEL(p));
          if (p < 1) id = requestAnimationFrame(step); else { delete tweens[k]; resolve(); }
        });
      });
    }
    // Opacity (plus optional transform) animation with the decelerate curve.
    function fade(el, from, to, ms, extra) {
      el.getAnimations().forEach(function (a) { a.cancel(); });
      var kf = [{ opacity: from }, { opacity: to }];
      if (extra) { Object.assign(kf[0], extra[0]); Object.assign(kf[1], extra[1]); }
      var a = el.animate(kf, { duration: reduced ? 0 : ms, easing: 'cubic-bezier(.25,.46,.45,.94)', fill: 'forwards' });
      return a.finished.catch(function () {});
    }
    function clearAnims(el) { el.getAnimations().forEach(function (a) { a.cancel(); }); }

    function drawBars() {
      // HardeningGuards.barHalfHeight: 2dp minimum, 18dp lane, capped by the 24dp view; 1.5dp of it is the cap.
      drawWave(wave, Array.prototype.map.call(bloom.h, function (h) { return Math.min(11, 2 + h * 16) - 1.5; }), 24);
    }
    function frame(t) {
      var dt = last ? Math.min(0.1, (t - last) / 1000) : 1 / 60;
      last = t;
      var moving = bloom.step(dt, t);
      drawBars();
      raf = moving ? requestAnimationFrame(frame) : (last = 0, 0);
    }
    function kick() { if (!raf) raf = requestAnimationFrame(frame); }
    function clearBars() { clearInterval(player); player = 0; bloom = new Bloom(7); drawBars(); }

    function applyShape(name, ms) {
      var s = SHAPES[name](size());
      var ox = 0;
      if (name === 'dot') {
        // A dot hugs its docked edge: stop 4dp short of the window edge.
        var cell = Math.max(50, size());
        ox = Math.max(0, (cell - s.d) / 2 - 4) * (root.dataset.dock === 'left' ? -1 : 1);
      }
      var glyphTo = name === 'dot' ? 0 : 1;
      if (ms) fade(glyph, parseFloat(getComputedStyle(glyph).opacity), glyphTo, ms);
      else { clearAnims(glyph); glyph.style.opacity = glyphTo; }
      return Promise.all([tween('d', s.d, ms), tween('round', s.round, ms), tween('ox', ox, ms)]);
    }
    function phase(p) { root.dataset.phase = p; }
    function showPill(mode) {
      clearAnims(pill);
      pill.style.display = 'block';
      primary.innerHTML = mode === 'hold' ? '<span class="mw-mark">' + MARK + '</span>' : CHECK;
    }
    function resetPill() {
      pill.style.display = 'none';
      [pill, primary, cancelCtl, barsBox].forEach(clearAnims);
      cancelCtl.style.opacity = '';
      setVar('w', 52); setVar('t', 0); clearBars();
    }
    function resetHold() {
      hold.style.display = 'none'; lockArmed = cancelArmed = unstuck = false;
      [lock, stop].forEach(clearAnims);
      [lock, stop, gUp, gDown].forEach(function (el) { el.classList.remove('armed'); });
    }
    // The bubble window hides while the bar owns the recording, then returns (85ms).
    function bubble(on, ms) {
      clearAnims(win);
      win.style.opacity = on ? '' : '0';
      if (on && ms) return fade(win, 0, opacity(), ms);
      return Promise.resolve();
    }

    function num(k, d) { var v = parseFloat(getComputedStyle(root).getPropertyValue(k)); return isNaN(v) ? d : v; }
    function track() {
      var sx = num('--mw-snooze-x', 0), sy = num('--mw-snooze-y', 160);
      var armed = drag.ready && Math.hypot(drag.fx - sx, drag.fy - sy) <= (drag.armed ? 96 : 64);
      // Captured: center the drawn surface on the target (a dot sits off-center by --ox).
      drag.tx = armed ? sx - vars.ox : drag.fx;
      drag.ty = armed ? sy : drag.fy;
      if (armed !== drag.armed) {
        drag.armed = armed;
        fade(snooze, parseFloat(getComputedStyle(snooze).opacity), armed ? 1 : 0.65, 75,
          [{ translate: '0 0', scale: getComputedStyle(snooze).scale === 'none' ? 1 : getComputedStyle(snooze).scale }, { translate: '0 0', scale: armed ? 1.08 : 1 }]);
      }
      if (!drag.raf) drag.raf = requestAnimationFrame(follow);
    }
    // One position writer per frame, eased toward the destination (1 - e^(-30 dt)).
    function follow(now) {
      var dt = drag.last ? Math.min(0.05, (now - drag.last) / 1000) : 1 / 60;
      drag.last = now;
      var k = reduced ? 1 : 1 - Math.exp(-30 * dt);
      var x = vars.x + (drag.tx - vars.x) * k, y = vars.y + (drag.ty - vars.y) * k;
      var settled = Math.abs(drag.tx - x) < 0.2 && Math.abs(drag.ty - y) < 0.2;
      setVar('x', settled ? drag.tx : x); setVar('y', settled ? drag.ty : y);
      drag.raf = settled || !drag.on ? 0 : requestAnimationFrame(follow);
      if (!drag.raf) drag.last = 0;
    }
    function hideTarget() {
      clearTimeout(drag.reveal); clearAnims(snooze);
      if (drag.raf) cancelAnimationFrame(drag.raf);
      drag.on = drag.ready = drag.armed = false; drag.raf = drag.last = 0;
    }

    var api = {
      el: root,
      // Static poses for stills (no motion).
      setState: function (s) {
        resetPill(); resetHold(); hideTarget(); setVar('x', 0); setVar('y', 0); bubble(true, 0);
        applyShape(s === 'xs' || s === 'small' || s === 'dot' ? s : 'full', 0);
        phase(s === 'recording' || s === 'hold' || s === 'processing' ? s : 'idle');
        if (s === 'recording' || s === 'hold') {
          bubble(false);
          showPill(s);
          setVar('w', s === 'hold' ? 139 : 172);
          cancelCtl.style.opacity = s === 'recording' ? 1 : 0;
          if (s === 'hold') hold.style.display = 'block';
        }
      },
      // Bubble window enter (100ms, 0.96 -> 1) and exit (60ms, -> 0.97).
      show: function () { clearAnims(win); win.style.opacity = ''; return fade(win, 0, opacity(), 100, [{ scale: 0.96 }, { scale: 1 }]); },
      hide: function () { return fade(win, opacity(), 0, 60, [{ scale: 1 }, { scale: 0.97 }]); },
      // Idle shrink after the idle delay (180ms morph, icon fades for the dot).
      shrink: function (name) { return applyShape(name || 'small', 180); },
      // Tap: the bubble hands off to the bar; the primary scales in from the bubble size (120ms).
      tap: function () {
        phase('recording');
        var from = Math.min(1, Math.max(0.1, vars.d / 52));
        bubble(false);
        showPill('recording');
        setVar('w', 52);
        fade(primary, 0.5, 1, 120, [{ scale: from }, { scale: 1 }]);
        fade(cancelCtl, 0, 1, 100);
        return tween('w', 172, 120);
      },
      // Hold: shorter stage; lock and stop fade in (85ms) once the hold is confirmed.
      holdStart: function () {
        phase('hold');
        var from = Math.min(1, Math.max(0.1, vars.d / 52));
        bubble(false);
        showPill('hold');
        setVar('w', 52); setVar('t', 0);
        cancelCtl.style.opacity = 0;
        fade(primary, 0.4, 0.8, 120, [{ scale: from }, { scale: 1 }]);
        return tween('w', 139, 120).then(function () { return wait(holdDelay); }).then(function () {
          if (root.dataset.phase !== 'hold') return;
          hold.style.display = 'block';
          return Promise.all([fade(lock, 0, 0.8, 85), fade(stop, 0, opacity(), 85)]);
        });
      },
      // Finger travel while holding (dp). Magnet: 18dp to unstick, 10dp to re-stick; capture 20dp, release 34dp.
      holdTo: function (dy) {
        if (root.dataset.phase !== 'hold') return;
        var up = dy < 0, distance = Math.abs(dy), limit = 89;
        unstuck = distance > (unstuck ? 10 : 18);
        var wasArmed = up ? lockArmed : cancelArmed;
        var armed = unstuck && Math.max(0, limit - distance) <= (wasArmed ? 34 : 20);
        var travel = (!unstuck ? 0 : armed ? limit : Math.min(distance, limit)) * (up ? -1 : 1);
        lockArmed = up && armed; cancelArmed = !up && armed;
        lock.classList.toggle('armed', lockArmed); gUp.classList.toggle('armed', lockArmed);
        stop.classList.toggle('armed', cancelArmed); gDown.classList.toggle('armed', cancelArmed);
        setVar('t', travel);
      },
      // Release: armed lock locks, armed cancel discards, otherwise it finishes.
      release: function () {
        if (lockArmed) return api.lock();
        if (cancelArmed) return api.cancel();
        return api.finish();
      },
      // Lock: the hold bar grows into the tap bar and returns to the resting height (120ms).
      lock: function () {
        resetHold();
        phase('recording');
        primary.innerHTML = CHECK;
        fade(primary, 0.8, 1, 100);
        fade(cancelCtl, 0, 1, 100);
        return Promise.all([tween('w', 172, 120), tween('t', 0, 120)]);
      },
      // Finish: X fades (80ms), bars fade (100ms), the bar collapses into the bubble (120ms), dots run.
      finish: function () {
        resetHold();
        fade(cancelCtl, parseFloat(getComputedStyle(cancelCtl).opacity), 0, 80);
        fade(barsBox, 1, 0, 100);
        api.stop();
        return Promise.all([tween('w', 52, 120), tween('t', 0, 100)]).then(function () {
          resetPill();
          phase('processing');
          return bubble(true, 0);
        });
      },
      // Transcript delivered: back to the idle button.
      done: function () { phase('idle'); return Promise.resolve(); },
      // Cancel: the bar fades out (65ms) and the bubble returns (85ms).
      cancel: function () {
        resetHold();
        api.stop();
        return fade(pill, 1, 0, 65).then(function () {
          resetPill(); phase('idle');
          return bubble(true, 85);
        });
      },
      // Drag to snooze (OverlayService.beginSnoozeDrag / trackSnooze). The target rises
      // 300ms into the drag (112dp, to 80%, 160ms); the button follows the finger and,
      // within 64dp of the target (let go past 96dp), snaps onto it: target 100% at 1.08x.
      dragStart: function () {
        hideTarget();
        drag.on = true; drag.fx = drag.fy = 0;
        return new Promise(function (resolve) {
          drag.reveal = setTimeout(function () {
            fade(snooze, 0, 0.8, 160, [{ translate: '0 calc(112 * var(--u))' }, { translate: '0 0' }]).then(function () {
              if (drag.on) { drag.ready = true; track(); }
              resolve();
            });
          }, reduced ? 0 : 300);
        });
      },
      dragTo: function (dx, dy) { drag.fx = dx; drag.fy = dy; track(); },
      // Release on the armed target snoozes: target goes, the button exits (60ms).
      // Otherwise the button snaps back to its docked edge.
      dragEnd: function () {
        var snoozed = drag.armed;
        hideTarget();
        if (snoozed) return api.hide().then(function () { return 'snoozed'; });
        setVar('x', 0);
        return Promise.resolve();
      },
      // First-run move hint: arrow bobs 8dp every 450ms (hides after 4s in the app).
      hint: function (on) { hintEl.classList.toggle('on', on !== false); },
      pushLevel: function (v) { bloom.push(v, performance.now()); kick(); },
      playLevels: function (levels, fps, loop) {
        clearInterval(player);
        var i = 0;
        player = setInterval(function () {
          if (i >= levels.length) { if (loop) i = 0; else { api.stop(); return; } }
          api.pushLevel(levels[i++]);
        }, 1000 / (fps || 30));
      },
      stop: function () { clearInterval(player); player = 0; api.pushLevel(0); },
      // Freeze bars at fixed 0..1 heights (for stills that must match a capture).
      setBars: function (heights) { api.stop(); cancelAnimationFrame(raf); raf = 0; for (var i = 0; i < COUNT; i++) bloom.h[i] = heights[i] || 0; drawBars(); }
    };
    api.setState(opts.state || root.dataset.state || 'idle');
    return api;
  }

  // Real level envelope of a spoken sentence (30 fps), from the capture session.
  var SPEECH = [0.155,0.21,0.241,0.427,0.736,0.644,0.558,0.431,0.374,0.178,0.12,0.116,0.104,0.035,0,0,0,0,0.015,0.459,0.654,0.305,0.094,0.326,0.413,0.412,0.24,0.225,0.06,0.216,0.427,0.401,0.123,0.097,0.164,0.512,0.377,0.237,0.238,0.429,0.403,0.235,0.039,0.155,0.446,0.624,0.613,0.501,0.384,0.267,0.198,0.077,0.063,0.094,0.016,0,0,0,0,0,0,0,0,0,0,0,0.144,0.254,0.294,0.302,0.931,0.666,0.076,0.2,0.653,0.585,0.295,0.125,0.212,0.55,0.977,1,0.651,0.42,0.144,0.18,0.452,0.674,0.631,0.491,0.339,0.161,0.347,0.322,0.039,0.046,0.112,0.655,0.967,0.669,0.434,0.279,0.284,0.107,0,0,0,0,0,0,0,0,0,0,0,0];

  // Shared with the Linux pill and the iPhone keyboard, which port the same BloomBars.
  window.MwFloat = { mount: mount, SPEECH: SPEECH, MARK: MARK, Bloom: Bloom, waveSvg: waveSvg, drawWave: drawWave };
})();
