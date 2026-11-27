/*
  MyWhisper floating button for the web. Markup, icons and bar motion follow
  the Android app (OverlayService.kt, BarsView.kt BloomBars, ic_float_*.xml).

  Usage:
    <div class="mw-float" data-state="idle"></div>
    const f = MwFloat.mount(el);       // builds the parts
    f.setState('recording');           // idle | xs | recording | hold | processing
    f.pushLevel(0.6);                   // 0..1 mic level, animates the bars
    f.playLevels(MwFloat.SPEECH, 30);   // replay a level envelope at N fps
*/
(function () {
  // App mark (assets/icons/symbolic.svg), framed like the 24dp ic_stat_sync status icon.
  var MARK = '<svg viewBox="108.6 89.4 1036.8 1036.8" aria-hidden="true"><g fill="currentColor">' +
    '<rect x="195" y="532" width="124" height="195" rx="62"/><rect x="350" y="430" width="137" height="384" rx="68.5"/>' +
    '<rect x="766" y="430" width="137" height="384" rx="68.5"/><rect x="934" y="532" width="124" height="195" rx="62"/>' +
    '<path d="M634 273.5Q625 273 616 274Q607 275 597 278Q587 281 579 285Q571 289 564 294Q557 299 550.5 305.5Q544 312 540 317.5Q536 323 532.5 329.5Q529 336 526 345.5Q523 355 522 362Q521 369 521 562Q521 755 522.5 764Q524 773 528.5 783.5Q533 794 538 801Q543 808 550 814.5Q557 821 562.5 824.5Q568 828 576.5 831.5Q585 835 591 836.5Q597 838 611.5 839.5Q626 841 631 842.5Q636 844 643 848Q650 852 654.5 857Q659 862 661.5 868.5Q664 875 664 882.5Q664 890 661.5 898Q659 906 650 922Q641 938 641.5 943Q642 948 644 949.5Q646 951 649 951.5Q652 952 668 942Q684 932 694.5 923Q705 914 710 908Q715 902 719 895Q723 888 726.5 875.5Q730 863 730.5 618.5Q731 374 729.5 363Q728 352 725 343Q722 334 716 324Q710 314 702 305.5Q694 297 687 292Q680 287 671.5 283Q663 279 653 276.5Q643 274 634 273.5Z"/></g></svg>';
  // ic_float_finish.xml / ic_float_cancel.xml / ic_float_lock.xml (24dp viewports).
  var CHECK = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M5 12l5 5L20 7" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"/></svg>';
  var CROSS = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M6 6l12 12M18 6L6 18" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"/></svg>';
  // android.R.drawable.ic_menu_close_clear_cancel: longer grey strokes than ic_float_cancel.
  var STOP = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 4l16 16M20 4L4 20" fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="round"/></svg>';
  // ic_float_processing.xml: three dots light up in turn (1.2s cycle, 200ms stagger).
  var DOTS = '<svg class="mw-dots" viewBox="0 0 24 24" aria-hidden="true"><circle cx="4" cy="12" r="2"/><circle cx="12" cy="12" r="2"/><circle cx="20" cy="12" r="2"/></svg>';
  var LOCK = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M7 10V7a5 5 0 0 1 10 0v3M5 10h14v11H5z" fill="none" stroke="currentColor" stroke-width="2"/><path d="M11 14h2v4h-2z" fill="currentColor"/></svg>';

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
  function mulberry(a) { return function () { a |= 0; a = a + 0x6D2B79F5 | 0; var t = Math.imul(a ^ a >>> 15, 1 | a); t = t + Math.imul(t ^ t >>> 7, 61 | t) ^ t; return ((t ^ t >>> 14) >>> 0) / 4294967296; }; }

  function mount(root) {
    root.classList.add('mw-float');
    if (!root.dataset.state) root.dataset.state = 'idle';
    root.innerHTML =
      '<span class="mw-guide up"></span><span class="mw-lock">' + LOCK + '</span>' +
      '<span class="mw-bubble"><span class="mw-glyph">' + MARK + DOTS + '</span></span>' +
      '<span class="mw-guide down"></span><span class="mw-stop">' + STOP + '</span>' +
      '<span class="mw-pill"><span class="mw-ctl mw-cancel">' + CROSS + '</span>' +
      '<span class="mw-bars">' + new Array(COUNT + 1).join('<i></i>') + '</span>' +
      '<span class="mw-ctl mw-primary"></span></span>';
    var bars = root.querySelectorAll('.mw-bars i');
    var primary = root.querySelector('.mw-primary');
    var bloom = new Bloom(7), raf = 0, last = 0, player = 0;

    function draw() {
      for (var i = 0; i < COUNT; i++) {
        // HardeningGuards.barHalfHeight: 2dp minimum, 18dp lane, capped by the 24dp view.
        var half = Math.min(11, 2 + bloom.h[i] * 16);
        bars[i].style.setProperty('--h', (half * 2).toFixed(2));
      }
    }
    function frame(t) {
      var dt = last ? Math.min(0.1, (t - last) / 1000) : 1 / 60;
      last = t;
      var moving = bloom.step(dt, t);
      draw();
      raf = moving ? requestAnimationFrame(frame) : (last = 0, 0);
    }
    function kick() { if (!raf) raf = requestAnimationFrame(frame); }

    var api = {
      el: root,
      setState: function (s) {
        root.dataset.state = s;
        // Toggle shows the finish check; hold shows the app mark on the white control.
        primary.innerHTML = s === 'hold' ? '<span class="mw-mark">' + MARK + '</span>' : CHECK;
        if (s !== 'recording' && s !== 'hold') { api.stop(); bloom = new Bloom(7); draw(); }
      },
      pushLevel: function (v) { bloom.push(v, performance.now()); kick(); },
      playLevels: function (levels, fps, loop) {
        api.stop();
        var i = 0;
        player = setInterval(function () {
          if (i >= levels.length) { if (loop) i = 0; else { api.stop(); return; } }
          api.pushLevel(levels[i++]);
        }, 1000 / (fps || 30));
      },
      stop: function () { clearInterval(player); player = 0; api.pushLevel(0); },
      // Freeze bars at fixed 0..1 heights (for stills that must match a capture).
      setBars: function (heights) { api.stop(); for (var i = 0; i < COUNT; i++) bloom.h[i] = heights[i] || 0; draw(); }
    };
    api.setState(root.dataset.state);
    return api;
  }

  // Real level envelope of a spoken sentence (30 fps), from the capture session.
  var SPEECH = [0.155,0.21,0.241,0.427,0.736,0.644,0.558,0.431,0.374,0.178,0.12,0.116,0.104,0.035,0,0,0,0,0.015,0.459,0.654,0.305,0.094,0.326,0.413,0.412,0.24,0.225,0.06,0.216,0.427,0.401,0.123,0.097,0.164,0.512,0.377,0.237,0.238,0.429,0.403,0.235,0.039,0.155,0.446,0.624,0.613,0.501,0.384,0.267,0.198,0.077,0.063,0.094,0.016,0,0,0,0,0,0,0,0,0,0,0,0.144,0.254,0.294,0.302,0.931,0.666,0.076,0.2,0.653,0.585,0.295,0.125,0.212,0.55,0.977,1,0.651,0.42,0.144,0.18,0.452,0.674,0.631,0.491,0.339,0.161,0.347,0.322,0.039,0.046,0.112,0.655,0.967,0.669,0.434,0.279,0.284,0.107,0,0,0,0,0,0,0,0,0,0,0,0];

  window.MwFloat = { mount: mount, SPEECH: SPEECH, MARK: MARK };
})();
