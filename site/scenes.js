// Fills every [data-scene] with a live app scene and plays them in turn while they are on screen.
// The Android scene is also a demo: pressing its button takes over from the animation.
(function () {
  document.addEventListener('touchstart', function () {}, { passive: true }); // Safari on iPhone needs a touch listener to apply :active
  var reduced = matchMedia('(prefers-reduced-motion: reduce)').matches;
  var STILL = [.05, .15, .35, .6, .85, 1, .85, .6, .35, .15, .05];
  var COMBOS = [['Ctrl', 'Super'], ['F9'], ['Alt', 'Space'], ['Ctrl', 'Shift', 'D']];
  var TEXT = {
    en: {
      mailTitle: 'Reply to Maya', mailHello: 'Hi Maya,', mail: 'Thursday afternoon works for me. Could you send over the latest draft before we meet?',
      mine: 'Leaving the office now', theirs: 'We are at the table by the window. How far are you?', hint: 'Message',
      dictated: 'Ten minutes away. Please order me a coffee!', swiped: 'See you at home',
      pause: 'Pause animation', play: 'Play animation',
      idle: 'Tap or hold the microphone. Change how it looks with the controls below.', tap: 'Recording. Tap ✓ to insert or X to discard.',
      hold: 'Slide up to lock, down to cancel. Release to insert.', locked: 'Locked. Recording hands free. Tap ✓ to insert.',
      work: 'Transcribing…', done: 'Text inserted. Try again.', cancel: 'Recording discarded. Try again.',
      tag: 'Try it', button: 'Try the floating microphone button', insert: 'Insert', discard: 'Discard'
    },
    es: {
      mailTitle: 'Responder a Maya', mailHello: 'Hola, Maya:', mail: 'El jueves por la tarde me viene bien. ¿Me puedes pasar el último borrador antes de la reunión?',
      mine: 'Salgo ahora de la oficina', theirs: 'Estamos en la mesa de la ventana. ¿Cuánto te queda?', hint: 'Mensaje',
      dictated: 'En diez minutos estoy ahí. Pídeme un café, porfa.', swiped: 'Nos vemos en casa',
      pause: 'Pausar animación', play: 'Reproducir animación',
      idle: 'Toca el botón o mantenlo pulsado. Cambia su aspecto con los ajustes de abajo.', tap: 'Grabando. Toca ✓ para insertar o X para descartar.',
      hold: 'Desliza hacia arriba para dejarlo grabando o hacia abajo para cancelar. Suelta para insertar.', locked: 'Grabando sin mantener pulsado. Toca ✓ para insertar.',
      work: 'Transcribiendo…', done: 'Texto insertado. Vuelve a probar.', cancel: 'Grabación descartada. Vuelve a probar.',
      tag: 'Pruébalo', button: 'Probar el botón flotante del micrófono', insert: 'Insertar', discard: 'Descartar'
    }
  }[document.documentElement.lang];
  var spanish = document.documentElement.lang === 'es';
  var talkMs = MwFloat.SPEECH.length * 1000 / 30;
  function wait(ms) { return new Promise(function (resolve) { setTimeout(resolve, ms); }); }
  function svg(box, body) { return '<svg viewBox="' + box + '" aria-hidden="true">' + body + '</svg>'; }

  function gboard() {
    var html = '';
    function key(x, y, w, text, cls) { html += '<span class="' + (cls || '') + '" style="--x:' + x + ';--y:' + y + ';--w:' + w + '">' + text + '</span>'; }
    [['QWERTYUIOP', 4, 51], spanish ? ['ASDFGHJKLÑ', 4, 110] : ['ASDFGHJKL', 24.6, 110], ['ZXCVBNM', 65, 169]].forEach(function (r) {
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
    el.innerHTML = '<div class="dk"><div class="dk-window"><div class="dk-bar">' + TEXT.mailTitle + svg('0 0 16 16', '<path d="M3 3l10 10M13 3 3 13"/>') +
      '</div><div class="dk-text"><p>' + TEXT.mailHello + '</p><p><span class="typed"></span><i class="type-caret"></i></p></div></div><div class="dk-pill"></div></div>';
    var typed = el.querySelector('.typed'), pill = MwPill.mount(el.querySelector('.dk-pill'));
    var keys = document.querySelectorAll('.combo'), turn = 0;
    function show(combo) { keys.forEach(function (k) { k.innerHTML = combo.map(function (t) { return '<kbd>' + t + '</kbd>'; }).join('<span>+</span>'); }); }
    function press(on) { keys.forEach(function (k) { k.classList.toggle('down', on); }); }
    show(COMBOS[0]);
    if (reduced) { typed.textContent = TEXT.mail; pill.show(); pill.setBars(STILL); return null; }
    return function () {
      typed.textContent = '';
      show(COMBOS[turn++ % COMBOS.length]);
      return wait(500).then(function () { press(true); return pill.show(); })
        .then(function () { pill.playLevels(MwFloat.SPEECH, 30); return wait(talkMs); })
        .then(function () { press(false); return pill.processing(); })
        .then(function () { return wait(600); })
        .then(function () { typed.textContent = TEXT.mail; return pill.hide(); });
    };
  }

  function android(el) {
    el.innerHTML = '<div class="an-head">' + svg('0 0 24 24', '<path d="M20 11H7.8l5.6-5.6L12 4l-8 8 8 8 1.4-1.4L7.8 13H20z"/>') + '<i>S</i><b>Sam</b>' +
      svg('0 0 24 24', '<path d="M6.6 10.8a15 15 0 0 0 6.6 6.6l2.200-2.200a1 1 0 0 1 1-.2 11 11 0 0 0 3.6.6 1 1 0 0 1 1 1V20a1 1 0 0 1-1 1A17 17 0 0 1 3 4a1 1 0 0 1 1-1h3.5a1 1 0 0 1 1 1c0 1.2.2 2.4.6 3.6a1 1 0 0 1-.3 1z"/>') +
      svg('0 0 24 24', '<circle cx="12" cy="5" r="2"/><circle cx="12" cy="12" r="2"/><circle cx="12" cy="19" r="2"/>') + '</div><div class="ph"><div class="an-chat"><div class="mw-float"></div></div>' + gboard() + '</div>';
    var chat = document.getElementById('mwChat').content.firstElementChild.cloneNode(true);
    el.querySelector('.an-chat').prepend(chat);
    el.querySelectorAll('.an-head, .mw-chat, .gb').forEach(function (part) { part.setAttribute('aria-hidden', 'true'); });
    var button = MwFloat.mount(el.querySelector('.mw-float'), { dock: 'right' });
    var play = tryButton(el, button, chat);
    if (reduced) { button.setState('recording'); button.setBars(STILL); return null; }
    return play;
  }

  // The gestures of the app's button: tap, or hold and slide up to lock or down to cancel.
  // Two real buttons lie over the drawing, so a keyboard can use them too: Enter starts and inserts, Escape discards.
  function tryButton(el, button, chat) {
    var stage = el.closest('.stage'), status = stage.querySelector('.status');
    var main = document.createElement('button'), discard = document.createElement('button');
    var tag = document.createElement('span'), tune = stage.querySelector('.tune');
    var mode = 'auto', timer = 0, startY = 0, turn = 0, handled = false; // handled: a click already dealt with on release
    var resting = 'full', restTimer = 0, backTimer = 0; // resting: how the button looks when idle
    main.type = discard.type = 'button';
    main.className = 'try-main'; discard.className = 'try-discard';
    main.setAttribute('aria-label', TEXT.button); discard.setAttribute('aria-label', TEXT.discard);
    discard.hidden = true;
    tag.className = 'try-tag'; tag.textContent = TEXT.tag;
    main.append(tag);
    button.el.append(main, discard);
    status.textContent = TEXT.idle;

    function to(next) {
      mode = next;
      tag.hidden = next !== 'idle';
      discard.hidden = next !== 'tap' && next !== 'locked';
      main.setAttribute('aria-label', discard.hidden ? TEXT.button : TEXT.insert);
      status.textContent = TEXT[next];
    }
    // Like the app: back to full size to record, and the chosen idle look 2 s after the last use.
    function full(motion) { clearTimeout(restTimer); button.shrink('full'); return motion; }
    function rest(ms) {
      clearTimeout(restTimer);
      if (resting !== 'full') restTimer = setTimeout(function () { button.shrink(resting); }, ms || 2000);
    }
    // Left alone, the demo starts playing by itself again, with the look the visitor chose.
    function back() {
      clearTimeout(backTimer);
      if (reduced) return;
      backTimer = setTimeout(function () {
        if (mode === 'press' || mode === 'hold' || mode === 'work') return back();
        if (recording()) { drop(); return back(); }
        to('idle'); mode = 'auto';
        advance();
      }, 10000);
    }
    ['pointerdown', 'pointerup', 'keydown', 'input'].forEach(function (type) { stage.addEventListener(type, back); });

    function begin() {
      turn++; // ends the animation, or an earlier try that is still finishing
      clearTimeout(restTimer);
      button.stop(); button.setState('idle');
      chat.removeAttribute('data-typed');
    }
    function tap() { begin(); to('tap'); button.tap(); button.playLevels(MwFloat.SPEECH, 30, true); }
    function insert() { to('work'); finished(button.finish()); }
    function finished(motion) {
      var mine = turn;
      motion.then(function () { return wait(900); }).then(function () {
        if (mine !== turn) return;
        chat.dataset.typed = ''; button.done(); to('done'); rest();
      });
    }
    function drop() { to('cancel'); button.cancel(); rest(); }
    function recording() { return mode === 'tap' || mode === 'locked'; }

    main.addEventListener('pointerdown', function (e) {
      handled = false;
      if (e.button || recording() || mode === 'work') return;
      main.setPointerCapture(e.pointerId);
      startY = e.clientY;
      begin();
      mode = 'press';
      timer = setTimeout(function () { to('hold'); button.holdStart(); button.playLevels(MwFloat.SPEECH, 30, true); }, 180);
    });
    main.addEventListener('pointermove', function (e) {
      if (mode === 'hold') button.holdTo((e.clientY - startY) / (el.clientWidth / 411.4286));
    });
    main.addEventListener('pointerup', function () {
      clearTimeout(timer);
      if (mode !== 'press' && mode !== 'hold') return;
      handled = true;
      if (mode === 'press') return tap();
      var target = button.el.querySelector('.mw-lock.armed') ? 'locked' : button.el.querySelector('.mw-stop.armed') ? 'cancel' : 'work';
      var motion = button.release();
      to(target);
      if (target === 'work') finished(motion); else if (target === 'cancel') rest();
    });
    main.addEventListener('pointercancel', function () {
      clearTimeout(timer);
      if (mode === 'hold') drop(); else if (mode === 'press') to('idle');
    });
    main.addEventListener('contextmenu', function (e) { e.preventDefault(); }); // a long press on a phone
    main.addEventListener('click', function (e) {
      if (handled && e.detail) { handled = false; return; }
      if (recording()) insert();
      else if (!e.detail && mode !== 'work' && mode !== 'hold') tap();
    });
    discard.addEventListener('click', function () { drop(); main.focus({ preventScroll: true }); });
    el.addEventListener('keydown', function (e) { if (e.key === 'Escape' && recording()) { drop(); main.focus({ preventScroll: true }); } });

    tune.addEventListener('input', function (e) {
      if (e.target.name === 'size') button.el.style.setProperty('--mw-size', [38, 44, 50, 58, 66][e.target.value]);
      else if (e.target.name === 'opacity') button.el.style.setProperty('--mw-opacity', e.target.value / 100);
      else resting = e.target.value;
      if (recording() || mode === 'press' || mode === 'hold' || mode === 'work') return;
      turn++; // ends the animation
      button.stop(); button.setState('idle');
      to('idle');
      rest(e.target.name === 'idle' ? 500 : 0);
    });

    // The animation, until someone presses the button.
    return function () {
      if (mode !== 'auto') return null;
      var mine = turn;
      function step(run) { return function () { return mine === turn ? run() : null; }; }
      chat.removeAttribute('data-typed');
      return wait(500).then(step(function () { return full(button.tap()); }))
        .then(step(function () { button.playLevels(MwFloat.SPEECH, 30); return wait(talkMs); }))
        .then(step(function () { return button.finish(); }))
        .then(step(function () { return wait(700); }))
        .then(step(function () { chat.dataset.typed = ''; rest(); return button.done(); }));
    };
  }

  function iphone(el) {
    el.innerHTML = '<div class="ip ip-head">' + svg('0 0 24 24', '<path d="M15 4l-8 8 8 8"/>') + '<i>L</i><span>Leo</span></div><div class="ph ip"><p class="ip-bubble mine">' + TEXT.mine + '</p><p class="ip-bubble">' + TEXT.theirs + '</p><div class="ip-compose"><span class="ip-plus">' +
      svg('0 0 16 16', '<path d="M8 1v14M1 8h14"/>') + '</span><div class="ip-field"><span class="typed"></span><i class="type-caret"></i><span class="ip-hint">' + TEXT.hint + '</span><span class="ip-send">' +
      svg('0 0 24 24', '<path d="M12 20V4M5 11l7-7 7 7"/>') + '</span></div></div><div class="kb"></div><div class="ip-dock">' +
      svg('0 0 24 24', '<circle cx="12" cy="12" r="9.5"/><ellipse cx="12" cy="12" rx="4.3" ry="9.5"/><path d="M2.5 12h19M4 7h16M4 17h16"/>') + '</div></div>';
    var field = el.querySelector('.ip-field'), typed = el.querySelector('.typed'), hint = el.querySelector('.ip-hint');
    var keyboard = MwKeyboard.mount(el.querySelector('.kb'));
    function text(value) { typed.textContent = value; hint.hidden = !!value; field.classList.toggle('has-text', !!value); }
    if (reduced) { keyboard.setState('recording'); keyboard.setBars(STILL); return null; }
    // Swipe typing first, because it is short; then dictation, in turns.
    var turn = 0;
    function swipe(words, done) {
      if (!words.length) { keyboard.words([]); return wait(300); }
      return keyboard.swipe(words[0]).then(function () {
        text(done + words[0]); keyboard.shift(false); keyboard.words([words[0]]);
        return wait(260);
      }).then(function () { return swipe(words.slice(1), done + words[0] + ' '); });
    }
    return function () {
      text(''); keyboard.shift(true);
      if (turn++ % 2 === 0) return wait(600).then(function () { return swipe(TEXT.swiped.split(' '), ''); });
      return wait(500).then(function () { keyboard.setState('recording'); keyboard.playLevels(MwFloat.SPEECH, 30); return wait(talkMs); })
        .then(function () { keyboard.setState('processing'); return wait(900); })
        .then(function () { text(TEXT.dictated); keyboard.setState('idle'); });
    };
  }

  var kinds = { desktop: desktop, android: android, iphone: iphone };
  var scenes = Array.prototype.map.call(document.querySelectorAll('[data-scene]'), function (el) {
    el.classList.add('scene', el.dataset.scene);
    return { el: el, play: kinds[el.dataset.scene](el), visible: false };
  });
  if (reduced) return;

  var next = 0, playing = null, paused = false;
  function advance() {
    // A scene that has left the screen finishes there, without holding up the visible one.
    if (paused || (playing && playing.visible)) return;
    for (var i = 0; i < scenes.length; i++) {
      var index = (next + i) % scenes.length;
      if (scenes[index].visible && !scenes[index].busy && start(scenes[index])) { next = (index + 1) % scenes.length; return; }
    }
  }
  function start(scene) {
    var turn = scene.play();
    if (!turn) return false;
    playing = scene; scene.busy = true;
    turn.then(function () { return wait(1200); }).then(function () {
      scene.busy = false;
      if (playing === scene) playing = null;
      advance();
    });
    return true;
  }
  var pauseButton = document.getElementById('pause');
  if (pauseButton) {
    pauseButton.hidden = false;
    pauseButton.addEventListener('click', function () {
      paused = !paused;
      pauseButton.textContent = paused ? TEXT.play : TEXT.pause;
      advance();
    });
  }
  var watcher = new IntersectionObserver(function (entries) {
    entries.forEach(function (entry) { scenes.forEach(function (s) { if (s.el === entry.target) s.visible = entry.isIntersecting; }); });
    advance();
  }, { threshold: 0.4 });
  scenes.forEach(function (s) { watcher.observe(s.el); });
})();
