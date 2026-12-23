// Fills every [data-scene] with a live app scene and plays them in turn while they are on screen.
(function () {
  var reduced = matchMedia('(prefers-reduced-motion: reduce)').matches;
  var STILL = [.05, .15, .35, .6, .85, 1, .85, .6, .35, .15, .05];
  var COMBOS = [['Ctrl', 'Super'], ['F9'], ['Alt', 'Space'], ['Ctrl', 'Shift', 'D']];
  var talkMs = MwFloat.SPEECH.length * 1000 / 30;
  function wait(ms) { return new Promise(function (resolve) { setTimeout(resolve, ms); }); }
  function svg(box, body) { return '<svg viewBox="' + box + '" aria-hidden="true">' + body + '</svg>'; }

  function gboard() {
    var html = '';
    function key(x, y, w, text, cls) { html += '<span class="' + (cls || '') + '" style="--x:' + x + ';--y:' + y + ';--w:' + w + '">' + text + '</span>'; }
    [['QWERTYUIOP', 4, 51], ['ASDFGHJKL', 24.6, 110], ['ZXCVBNM', 65, 169]].forEach(function (r) {
      r[0].split('').forEach(function (t, i) { key(r[1] + i * 40.8, r[2], 35.6, t); });
    });
    key(4, 169, 56, svg('0 0 24 24', '<path d="M12 4 4 12.5h4.5V19h7v-6.5H20z"/>'), 'fn');
    key(351, 169, 56, svg('0 0 24 24', '<path d="M8 5h12a1.5 1.5 0 0 1 1.5 1.5v11A1.5 1.5 0 0 1 20 19H8l-5.5-7zM11.5 9.5l5 5m0-5-5 5" fill="none" stroke="currentColor" stroke-width="1.8"/>'), 'fn');
    key(4, 228, 56, '?123', 'fn round');
    key(65.5, 228, 35.6, ',', 'fn');
    key(106, 228, 35.6, svg('0 0 24 24', '<g fill="none" stroke="currentColor" stroke-width="1.8"><circle cx="12" cy="12" r="8.5"/><path d="M8 14a4.5 4.5 0 0 0 8 0M9 9.2v.8M15 9.2v.8" stroke-linecap="round"/></g>'));
    key(147, 228, 158, '');
    key(310, 228, 35.6, '.', 'fn');
    key(351, 228, 56, svg('0 0 24 24', '<path d="M19.5 7v4.5H5.5M9 7.5l-4 4 4 4" fill="none" stroke="currentColor" stroke-width="1.9"/>'), 'fn round');
    [['M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h6v6h-6z', 4], ['M7 4h10a2 2 0 0 1 2 2v13a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2zm0 2v13h10V6zm2 3h6v1.7H9zm0 4h6v1.7H9z', 187],
     ['M12 14a3 3 0 0 0 3-3V6a3 3 0 0 0-6 0v5a3 3 0 0 0 3 3zm5-3a5 5 0 0 1-10 0H5a7 7 0 0 0 6 6.9V21h2v-3.1A7 7 0 0 0 19 11z', 370]].forEach(function (t) { key(t[1], 0, 35.6, svg('0 0 24 24', '<path fill-rule="evenodd" d="' + t[0] + '"/>'), 'tool'); });
    return '<div class="gb">' + html + '</div>';
  }

  function desktop(el) {
    el.innerHTML = '<div class="dk"><div class="dk-window"><div class="dk-bar">Reply to Maya' + svg('0 0 16 16', '<path d="M3 3l10 10M13 3 3 13"/>') +
      '</div><div class="dk-text"><p>Hi Maya,</p><p><span class="typed"></span><i class="type-caret"></i></p></div></div><div class="dk-pill"></div></div>';
    var typed = el.querySelector('.typed'), pill = MwPill.mount(el.querySelector('.dk-pill'));
    var keys = document.querySelectorAll('.combo'), turn = 0;
    var TEXT = 'Thanks for the draft. The second page reads much better now, and I would only change the title.';
    function show(combo) { keys.forEach(function (k) { k.innerHTML = combo.map(function (t) { return '<kbd>' + t + '</kbd>'; }).join('<span>+</span>'); }); }
    function press(on) { keys.forEach(function (k) { k.classList.toggle('down', on); }); }
    show(COMBOS[0]);
    if (reduced) { typed.textContent = TEXT; pill.show(); pill.setBars(STILL); return null; }
    return function () {
      typed.textContent = '';
      show(COMBOS[turn++ % COMBOS.length]);
      return wait(500).then(function () { press(true); return pill.show(); })
        .then(function () { pill.playLevels(MwFloat.SPEECH, 30); return wait(talkMs); })
        .then(function () { press(false); return pill.processing(); })
        .then(function () { return wait(600); })
        .then(function () { typed.textContent = TEXT; return pill.hide(); });
    };
  }

  function android(el) {
    el.innerHTML = '<div class="an-head">' + svg('0 0 24 24', '<path d="M20 11H7.8l5.6-5.6L12 4l-8 8 8 8 1.4-1.4L7.8 13H20z"/>') + '<i></i><b>Sam</b>' +
      svg('0 0 24 24', '<path d="M6.6 10.8a15 15 0 0 0 6.6 6.6l2.200-2.200a1 1 0 0 1 1-.2 11 11 0 0 0 3.6.6 1 1 0 0 1 1 1V20a1 1 0 0 1-1 1A17 17 0 0 1 3 4a1 1 0 0 1 1-1h3.5a1 1 0 0 1 1 1c0 1.2.2 2.4.6 3.6a1 1 0 0 1-.3 1z"/>') +
      svg('0 0 24 24', '<circle cx="12" cy="5" r="2"/><circle cx="12" cy="12" r="2"/><circle cx="12" cy="19" r="2"/>') + '</div><div class="ph"><div class="an-chat"><div class="mw-float"></div></div>' + gboard() + '</div>';
    var chat = document.getElementById('mwChat').content.firstElementChild.cloneNode(true);
    el.querySelector('.an-chat').prepend(chat);
    var button = MwFloat.mount(el.querySelector('.mw-float'), { dock: 'right' });
    if (reduced) { button.setState('recording'); button.setBars(STILL); return null; }
    return function () {
      chat.removeAttribute('data-typed');
      return wait(500).then(function () { return button.tap(); })
        .then(function () { button.playLevels(MwFloat.SPEECH, 30); return wait(talkMs); })
        .then(function () { return button.finish(); })
        .then(function () { return wait(700); })
        .then(function () { chat.dataset.typed = ''; return button.done(); });
    };
  }

  function iphone(el) {
    el.innerHTML = '<div class="ip ip-head">' + svg('0 0 24 24', '<path d="M15 4l-8 8 8 8"/>') + '<i>L</i><span>Leo</span></div><div class="ph ip"><p class="ip-bubble mine">Leaving the office now</p><p class="ip-bubble">We are at the table by the window. How far are you?</p><div class="ip-compose"><span class="ip-plus">' +
      svg('0 0 16 16', '<path d="M8 1v14M1 8h14"/>') + '</span><div class="ip-field"><span class="typed"></span><i class="type-caret"></i><span class="ip-hint">Message</span><span class="ip-send">' +
      svg('0 0 24 24', '<path d="M12 20V4M5 11l7-7 7 7"/>') + '</span></div></div><div class="kb"></div><div class="ip-dock">' +
      svg('0 0 24 24', '<circle cx="12" cy="12" r="9.5"/><ellipse cx="12" cy="12" rx="4.3" ry="9.5"/><path d="M2.5 12h19M4 7h16M4 17h16"/>') + '</div></div>';
    var field = el.querySelector('.ip-field'), typed = el.querySelector('.typed'), hint = el.querySelector('.ip-hint');
    var keyboard = MwKeyboard.mount(el.querySelector('.kb'));
    function text(value) { typed.textContent = value; hint.hidden = !!value; field.classList.toggle('has-text', !!value); }
    if (reduced) { keyboard.setState('recording'); keyboard.setBars(STILL); return null; }
    return function () {
      text('');
      return wait(500).then(function () { keyboard.setState('recording'); keyboard.playLevels(MwFloat.SPEECH, 30); return wait(talkMs); })
        .then(function () { keyboard.setState('processing'); return wait(900); })
        .then(function () { text('Ten minutes away. Please order me a coffee!'); keyboard.setState('idle'); });
    };
  }

  var kinds = { desktop: desktop, android: android, iphone: iphone };
  var scenes = Array.prototype.map.call(document.querySelectorAll('[data-scene]'), function (el) {
    el.classList.add('scene', el.dataset.scene);
    return { el: el, play: kinds[el.dataset.scene](el), visible: false };
  });
  if (reduced) return;

  var next = 0, playing = false, paused = false;
  function advance() {
    if (playing || paused) return;
    for (var i = 0; i < scenes.length; i++) {
      var scene = scenes[(next + i) % scenes.length];
      if (!scene.visible) continue;
      playing = true;
      next = (next + i + 1) % scenes.length;
      scene.play().then(function () { return wait(1200); }).then(function () { playing = false; advance(); });
      return;
    }
  }
  var pauseButton = document.getElementById('pause');
  if (pauseButton) {
    pauseButton.hidden = false;
    pauseButton.addEventListener('click', function () {
      paused = !paused;
      pauseButton.textContent = paused ? 'Play animation' : 'Pause animation';
      advance();
    });
  }
  var watcher = new IntersectionObserver(function (entries) {
    entries.forEach(function (entry) { scenes.forEach(function (s) { if (s.el === entry.target) s.visible = entry.isIntersecting; }); });
    advance();
  }, { threshold: 0.4 });
  scenes.forEach(function (s) { watcher.observe(s.el); });
})();
