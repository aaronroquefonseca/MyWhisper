/*
  MyWhisper iPhone keyboard for the web. Needs ../android/mw-float.js first
  (shared Bloom, app mark and sample speech; the iPhone app ports the same bars).

  const k = MwKeyboard.mount(el);
  k.setState('idle' | 'recording' | 'processing')
  k.words(['The', 'I', "I'm"])     suggestions
  k.shift(true | false)            capital or small letters
  k.swipe('word')                  draws the swipe over the letters; resolves at the end
  k.playLevels(levels, fps) / k.setBars([11 x 0..1]) / k.stop()
  The layout follows opts.lang or the page language: 'en' or 'es'.
*/
(function () {
  var W = 402, PAD = 6, GAP = 6, ROW = 43, STEP = 55, TOP = 42;
  function icon(d) { return '<svg viewBox="0 0 24 24" aria-hidden="true">' + d + '</svg>'; }
  var ICONS = {
    shift: '<path d="M12 3.6 3.6 12.4h4.6v7h7.6v-7h4.6z" fill="currentColor"/>',
    back: '<path d="M8.4 5h11a1.8 1.8 0 0 1 1.8 1.8v10.4a1.8 1.8 0 0 1-1.8 1.8h-11a2 2 0 0 1-1.5-.7L2 12l4.9-6.3A2 2 0 0 1 8.4 5zM11 9.2l5.6 5.6M16.6 9.2 11 14.8"/>',
    smile: '<circle cx="12" cy="12" r="9.2"/><path d="M8 14.2a4.7 4.7 0 0 0 8 0"/><path d="M9 9.2v.8M15 9.2v.8" stroke-width="2.4"/>',
    enter: '<path d="M20.5 5.5v5.3a2.2 2.2 0 0 1-2.2 2.2H4M8.2 8.6 3.8 13l4.4 4.4"/>',
    gear: '<path d="M9.40 4.31Q9.73 4.17 9.78 3.83L10.06 1.98Q10.22 0.99 11.22 0.99L12.78 0.99Q13.78 0.99 13.94 1.98L14.22 3.83Q14.27 4.17 14.60 4.31L15.60 4.72Q15.93 4.86 16.21 4.65L17.72 3.55Q18.52 2.96 19.23 3.66L20.34 4.77Q21.04 5.48 20.45 6.28L19.35 7.79Q19.14 8.07 19.28 8.40L19.69 9.40Q19.83 9.73 20.17 9.78L22.02 10.06Q23.01 10.22 23.01 11.22L23.01 12.78Q23.01 13.78 22.02 13.94L20.17 14.22Q19.83 14.27 19.69 14.60L19.28 15.60Q19.14 15.93 19.35 16.21L20.45 17.72Q21.04 18.52 20.34 19.23L19.23 20.34Q18.52 21.04 17.72 20.45L16.21 19.35Q15.93 19.14 15.60 19.28L14.60 19.69Q14.27 19.83 14.22 20.17L13.94 22.02Q13.78 23.01 12.78 23.01L11.22 23.01Q10.22 23.01 10.06 22.02L9.78 20.17Q9.73 19.83 9.40 19.69L8.40 19.28Q8.07 19.14 7.79 19.35L6.28 20.45Q5.48 21.04 4.77 20.34L3.66 19.23Q2.96 18.52 3.55 17.72L4.65 16.21Q4.86 15.93 4.72 15.60L4.31 14.60Q4.17 14.27 3.83 14.22L1.98 13.94Q0.99 13.78 0.99 12.78L0.99 11.22Q0.99 10.22 1.98 10.06L3.83 9.78Q4.17 9.73 4.31 9.40L4.72 8.40Q4.86 8.07 4.65 7.79L3.55 6.28Q2.96 5.48 3.66 4.77L4.77 3.66Q5.48 2.96 6.28 3.55L7.79 4.65Q8.07 4.86 8.40 4.72z" stroke-width="1.75"/><circle cx="12" cy="12" r="3.6" stroke-width="1.75"/>', // gearshape, traced from the app's tab bar
    check: '<path d="M5 13l4.6 5L19 6" stroke-width="2.6"/>',
    cross: '<path d="M4 4l16 16M20 4 4 20" stroke-width="3.4"/>',
    dots: '<circle cx="4" cy="12" r="2"/><circle cx="12" cy="12" r="2"/><circle cx="20" cy="12" r="2"/>'
  };

  // placeRow: keys share the row by weight; inset is in key units on both sides.
  function row(index, keys, inset) {
    var units = keys.reduce(function (sum, k) { return sum + (k.w || 1); }, 2 * inset);
    var unit = (W - 2 * PAD - (keys.length - 1) * GAP - 2 * inset * GAP) / units;
    var x = PAD + inset * (unit + GAP);
    return keys.map(function (k) {
      var width = unit * (k.w || 1);
      var html = '<span class="mwk-key ' + (k.c || '') + '" style="--x:' + x.toFixed(2) + ';--y:' + (TOP + index * STEP) +
        ';--w:' + width.toFixed(2) + '">' + (k.i ? icon(ICONS[k.i]) : '<span>' + k.t + '</span>') + '</span>';
      x += width + GAP;
      return html;
    }).join('');
  }
  function letters(text) { return text.split('').map(function (t) { return { t: t, c: 'letter' }; }); }

  // Swipe trail (KeyboardViewController drawSwipeTrail): the last 0.2 s of the finger, two rounds
  // of corner cutting, a ribbon that tapers to nothing at the tail and is 7 pt wide at the finger.
  function ribbon(line) {
    for (var round = 0; round < 2 && line.length > 2; round++) {
      var next = [line[0]];
      for (var i = 0; i < line.length - 1; i++) {
        var a = line[i], b = line[i + 1];
        next.push([a[0] * .75 + b[0] * .25, a[1] * .75 + b[1] * .25], [a[0] * .25 + b[0] * .75, a[1] * .25 + b[1] * .75]);
      }
      next.push(line[line.length - 1]);
      line = next;
    }
    if (line.length < 2) return '';
    var lengths = [0], left = [], right = [], end = line[line.length - 1];
    for (var j = 1; j < line.length; j++) lengths.push(lengths[j - 1] + Math.hypot(line[j][0] - line[j - 1][0], line[j][1] - line[j - 1][1]));
    var total = Math.max(lengths[lengths.length - 1], 1);
    line.forEach(function (p, n) {
      var from = line[Math.max(n - 1, 0)], to = line[Math.min(n + 1, line.length - 1)];
      var length = Math.max(Math.hypot(to[0] - from[0], to[1] - from[1]), .001), half = 3.5 * lengths[n] / total;
      var x = -(to[1] - from[1]) / length * half, y = (to[0] - from[0]) / length * half;
      left.push((p[0] + x).toFixed(2) + ' ' + (p[1] + y).toFixed(2));
      right.unshift((p[0] - x).toFixed(2) + ' ' + (p[1] - y).toFixed(2));
    });
    return 'M' + left.concat(right).join('L') + 'ZM' + (end[0] - 3.5) + ' ' + end[1] + 'a3.5 3.5 0 1 0 7 0a3.5 3.5 0 1 0 -7 0Z';
  }

  function mount(root, opts) {
    var spanish = (opts && opts.lang || document.documentElement.lang) === 'es';
    root.classList.add('mw-keyboard');
    root.innerHTML =
      '<span class="mwk-words"><span></span><span></span><span></span></span>' +
      '<span class="mwk-face mwk-settings">' + icon(ICONS.gear) + '</span>' +
      '<span class="mwk-pill">' + icon(ICONS.cross) + '<span class="mwk-bars">' + MwFloat.waveSvg(24) + '</span></span>' +
      '<span class="mwk-face mwk-mic"><span class="mark">' + MwFloat.MARK + '</span><span class="check">' + icon(ICONS.check) +
      '</span><span class="dots">' + icon(ICONS.dots) + '</span></span>' +
      row(0, letters('QWERTYUIOP'), 0) +
      row(1, letters(spanish ? 'ASDFGHJKLÑ' : 'ASDFGHJKL'), spanish ? 0 : 0.5) +
      row(2, [{ i: 'shift', w: 1.35, c: 'special shift' }].concat(letters('ZXCVBNM'), [{ i: 'back', w: 1.35, c: 'special' }]), 0) +
      row(3, [{ t: '123', w: 1.15, c: 'special' }, { i: 'smile', c: 'special' }, { t: '\u2039  ' + (spanish ? 'Español' : 'English') + '  \u203a', w: 4.6, c: 'space' }, { i: 'enter', w: 2.1, c: 'special' }], 0) +
      '<svg class="mwk-trail" viewBox="0 0 402 250" aria-hidden="true"><path/></svg>';
    var wave = root.querySelector('.mwk-bars path'), slots = root.querySelectorAll('.mwk-words span');
    var trail = root.querySelector('.mwk-trail'), centers = {};
    root.querySelectorAll('.letter').forEach(function (key) {
      var at = function (name) { return parseFloat(key.style.getPropertyValue(name)); };
      centers[key.textContent.toLowerCase()] = [at('--x') + at('--w') / 2, at('--y') + ROW / 2];
    });
    var bloom = new MwFloat.Bloom(7), player = 0, raf = 0, last = 0;

    // KeyboardBarsView: 2..18 pt half height, capped by its 24 pt view.
    function draw(levels) {
      MwFloat.drawWave(wave, Array.prototype.map.call(levels, function (h) { return Math.min(2 + h * 16, 11) - 1.5; }), 24);
    }
    function frame(now) {
      bloom.step(last ? Math.min(0.1, (now - last) / 1000) : 1 / 60, now);
      last = now;
      draw(bloom.h);
      raf = requestAnimationFrame(frame);
    }
    var api = {
      el: root,
      setState: function (state) {
        if (state !== 'recording') api.stop();
        root.dataset.state = state;
      },
      words: function (list) { slots.forEach(function (slot, i) { slot.textContent = list[i] || ''; }); },
      shift: function (on) { root.dataset.shift = on ? 'on' : 'off'; },
      swipe: function (word) {
        var stops = word.toLowerCase().split('').map(function (c) { return centers[c]; });
        var points = [], begin = performance.now(), leg = 0, legStart = 0;
        // A finger slows down at each letter; longer moves take longer.
        function time(n) { return 90 + 1.1 * Math.hypot(stops[n + 1][0] - stops[n][0], stops[n + 1][1] - stops[n][1]); }
        trail.classList.remove('gone');
        return new Promise(function (resolve) {
          requestAnimationFrame(function step(now) {
            var t = now - begin;
            while (leg < stops.length - 1 && t - legStart > time(leg)) { legStart += time(leg); leg++; }
            var done = leg >= stops.length - 1, p = done ? 1 : Math.max(0, (t - legStart) / time(leg));
            var ease = .5 * p + .5 * p * p * (3 - 2 * p), a = stops[leg], b = stops[done ? leg : leg + 1];
            points.push([a[0] + (b[0] - a[0]) * ease, a[1] + (b[1] - a[1]) * ease, now]);
            points = points.filter(function (q) { return now - q[2] <= 200; });
            trail.firstChild.setAttribute('d', ribbon(points));
            if (!done) return requestAnimationFrame(step);
            trail.classList.add('gone');
            resolve();
          });
        });
      },
      setBars: draw,
      playLevels: function (levels, fps) {
        api.stop();
        bloom = new MwFloat.Bloom(7);
        var i = 0;
        player = setInterval(function () { bloom.push(i < levels.length ? levels[i++] : 0, performance.now()); }, 1000 / (fps || 30));
        last = 0; raf = requestAnimationFrame(frame);
      },
      stop: function () { clearInterval(player); cancelAnimationFrame(raf); }
    };
    api.words(spanish ? ['El', 'La', 'No'] : ['I', 'The', 'I\u2019m']);
    api.shift(true);
    api.setState('idle');
    return api;
  }
  window.MwKeyboard = { mount: mount };
})();
