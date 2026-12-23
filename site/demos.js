// "How you dictate": the Linux and Android demos take turns while the section is on screen.
(function () {
  var section = document.getElementById('dictation');
  var pauseButton = document.getElementById('pause');
  var linux = document.getElementById('demoLinux');
  var android = document.getElementById('demoAndroid');

  var chat = document.getElementById('mwChat').content.firstElementChild.cloneNode(true);
  android.querySelector('.chat').prepend(chat);
  var pill = MwPill.mount(linux.querySelector('.desk-pill'));
  var button = MwFloat.mount(android.querySelector('.mw-float'), { dock: 'right' });
  var talkMs = MwFloat.SPEECH.length * 1000 / 30;

  // Without motion, show each app mid-recording.
  if (matchMedia('(prefers-reduced-motion: reduce)').matches) {
    pill.show();
    button.setState('recording');
    button.setBars([.05, .15, .35, .6, .85, 1, .85, .6, .35, .15, .05]);
    return;
  }

  function wait(ms) { return new Promise(function (resolve) { setTimeout(resolve, ms); }); }

  function playLinux() {
    chat.removeAttribute('data-typed');
    linux.classList.add('down');
    return pill.show()
      .then(function () { pill.playLevels(MwFloat.SPEECH, 30); return wait(talkMs); })
      .then(function () { linux.classList.remove('down'); return pill.processing(); })
      .then(function () { return wait(700); })
      .then(function () { return pill.hide(); });
  }
  function playAndroid() {
    return button.tap()
      .then(function () { button.playLevels(MwFloat.SPEECH, 30); return wait(talkMs); })
      .then(function () { return button.finish(); })
      .then(function () { return wait(700); })
      .then(function () { chat.dataset.typed = ''; return button.done(); });
  }
  var demos = [playLinux, playAndroid];

  var next = 0, visible = false, paused = false, playing = false;
  function play() {
    if (playing || paused || !visible) return;
    playing = true;
    demos[next]()
      .then(function () { return wait(1800); })
      .then(function () { next = (next + 1) % demos.length; playing = false; play(); });
  }
  pauseButton.hidden = false;
  pauseButton.addEventListener('click', function () {
    paused = !paused;
    pauseButton.textContent = paused ? 'Play animation' : 'Pause animation';
    play();
  });
  new IntersectionObserver(function (entries) {
    visible = entries[0].isIntersecting;
    play();
  }, { threshold: 0.25 }).observe(section);
})();
