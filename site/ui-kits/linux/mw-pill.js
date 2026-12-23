/*
  MyWhisper Linux recording pill for the web. Needs ../android/mw-float.js
  first (shared Bloom port of the phone's BloomBars, as in src/viz.rs).

  const p = MwPill.mount(el);
  p.show()        pop in from 75% with a fade, 220 ms ease-out-cubic (overlay.rs ANIM_MS)
  p.processing()  bars settle and fade while the pill contracts to the spinner (~200 ms)
  p.hide()        fade out, 120 ms (HIDE_MS)
  p.playLevels(levels, fps, loop) / p.pushLevel(0..1) / p.stop()
  p.setBars([11 x 0..1])  hold the bars still
  Each motion returns a Promise.
*/
(function () {
  var MIN = 4, LANE = 18, W = 91, W_SPIN = 58;
  var reduced = typeof matchMedia === 'function' && matchMedia('(prefers-reduced-motion: reduce)').matches;
  function easeOutCubic(t) { return 1 - Math.pow(1 - t, 3); }

  function mount(root) {
    root.classList.add('mwl-pill');
    root.innerHTML = '<span class="mwp-bars">' + MwFloat.waveSvg(26) + '</span>' +
      '<svg class="mwp-spin" viewBox="0 0 30 26" aria-hidden="true">' +
      '<path class="trail" fill="none" stroke="#fff" stroke-width="2.5"/>' +
      '<path class="head" fill="none" stroke="#fff" stroke-width="3"/>' +
      '<circle class="core" cx="15" cy="13" fill="#fff"/></svg>';
    var barsBox = root.querySelector('.mwp-bars'), wave = barsBox.querySelector('path'), spin = root.querySelector('.mwp-spin');
    var trail = spin.querySelector('.trail'), head = spin.querySelector('.head'), core = spin.querySelector('.core');
    var bloom = new MwFloat.Bloom(7), player = 0, raf = 0, last = 0;
    var blend = 0, blendTarget = 0, phase = 0, frozen = null;

    function arc(r, a0, a1) {
      var x0 = 15 + r * Math.cos(a0), y0 = 13 + r * Math.sin(a0), x1 = 15 + r * Math.cos(a1), y1 = 13 + r * Math.sin(a1);
      return 'M' + x0.toFixed(2) + ' ' + y0.toFixed(2) + 'A' + r + ' ' + r + ' 0 ' + (a1 - a0 > Math.PI ? 1 : 0) + ' 1 ' + x1.toFixed(2) + ' ' + y1.toFixed(2);
    }
    function draw() {
      var hs = frozen || bloom.h;
      // viz.rs strokes each bar at this length and lets the round caps add 1.5 px at both ends.
      MwFloat.drawWave(wave, Array.prototype.map.call(hs, function (h) {
        return Math.max(1, (MIN + Math.min(1, Math.max(0, h)) * (LANE - MIN)) * (1 - 0.55 * blend)) / 2;
      }), 26);
      barsBox.style.opacity = 1 - blend;
      // Spinner blooms from half size as it fades in (alpha = blend).
      var r = 9 * (0.5 + 0.5 * blend), a = phase * 2.2;
      spin.style.opacity = blend;
      trail.setAttribute('d', arc(r, a - 2.4, a - 0.5)); trail.style.opacity = 0.3;
      head.setAttribute('d', arc(r, a, a + 1.75)); head.style.opacity = 0.95;
      core.setAttribute('r', Math.max(0.8, 1.6 + Math.sin(a) * 0.7).toFixed(2)); core.style.opacity = 0.9;
    }
    // ~30 fps like the GTK tick: bloom, blend (5/s) and spinner phase (4.5/s).
    function frame(t) {
      var dt = last ? Math.min(0.1, (t - last) / 1000) : 1 / 30;
      last = t;
      if (!frozen) bloom.step(dt, t);
      phase += dt * 4.5;
      blend = blendTarget > blend ? Math.min(blendTarget, blend + dt * 5) : Math.max(blendTarget, blend - dt * 5);
      if (reduced) blend = blendTarget;
      draw();
      raf = requestAnimationFrame(frame);
    }
    function run() { if (!raf) { last = 0; raf = requestAnimationFrame(frame); } }
    function halt() { cancelAnimationFrame(raf); raf = 0; }
    // Size and opacity together, like animate_resize.
    function animate(from, to, ms) {
      return new Promise(function (resolve) {
        var t0 = performance.now();
        (function step(now) {
          var p = reduced ? 1 : Math.min(1, (now - t0) / ms), e = easeOutCubic(p);
          Object.keys(to).forEach(function (k) {
            var v = from[k] + (to[k] - from[k]) * e;
            if (k === 'o') root.style.opacity = v; else root.style.setProperty('--' + k, v);
          });
          if (p < 1) requestAnimationFrame(step); else resolve();
        })(performance.now());
      });
    }

    var api = {
      el: root,
      show: function () {
        frozen = null; blend = blendTarget = 0; bloom = new MwFloat.Bloom(7); run();
        root.style.setProperty('--w', W);
        return animate({ s: 0.75, o: 0 }, { s: 1, o: 1 }, 220);
      },
      processing: function () {
        api.stop();
        frozen = Array.prototype.slice.call(bloom.h);
        blendTarget = 1;
        return animate({ w: W }, { w: W_SPIN }, 220);
      },
      hide: function () {
        return animate({ o: parseFloat(root.style.opacity) || 1 }, { o: 0 }, 120).then(function () {
          halt(); api.stop(); frozen = null; blend = blendTarget = 0;
        });
      },
      setBars: function (levels) { frozen = levels; },
      pushLevel: function (v) { bloom.push(v, performance.now()); },
      playLevels: function (levels, fps, loop) {
        clearInterval(player);
        var i = 0;
        player = setInterval(function () {
          if (i >= levels.length) { if (loop) i = 0; else { api.stop(); return; } }
          api.pushLevel(levels[i++]);
        }, 1000 / (fps || 30));
      },
      stop: function () { clearInterval(player); player = 0; api.pushLevel(0); }
    };
    draw();
    return api;
  }
  window.MwPill = { mount: mount };
})();
