// Injected at the top of every proxied HTML page (before any page script).
// Placeholders (substituted by the proxy): prefix, upstream origin, real path+query,
// ingress mount path ("" unless the app is mounted under a path by a front proxy).
(function (P, B, R, I) {
  var O = location.origin;
  window.__wdBase = B;

  // Page errors are kept for the browser UI diagnostics (window.__wdErrors).
  var errs = window.__wdErrors = [];
  function rec(m) { if (errs.length < 25) errs.push(String(m).slice(0, 300)); }
  window.addEventListener('error', function (e) {
    if (e.target && e.target !== window) rec('load failed: ' + (e.target.src || e.target.href || e.target.tagName));
    else rec((e.message || 'error') + ' @' + (e.filename || '') + ':' + (e.lineno || ''));
  }, true);
  window.addEventListener('unhandledrejection', function (e) {
    rec('promise: ' + (e.reason && e.reason.message || e.reason));
  });
  document.addEventListener('securitypolicyviolation', function (e) {
    rec('CSP: ' + e.violatedDirective + ' ' + e.blockedURI);
  });

  function hex(s) {
    var b = new TextEncoder().encode(s), r = '';
    for (var i = 0; i < b.length; i++) r += ('0' + b[i].toString(16)).slice(-2);
    return r;
  }

  // Map a URL used by page code to the matching proxied URL.
  // cross = also proxy other origins (fetch/XHR: avoids CORS failures).
  function fix(u, cross) {
    if (u instanceof URL) u = u.href;
    if (typeof u !== 'string') return u;
    if (u.charAt(0) === '/' && u.charAt(1) !== '/') {
      return u.indexOf(P + '/') === 0 || u === P ? u : P + u;
    }
    if (/^https?:\/\//i.test(u)) {
      try {
        var x = new URL(u), rest = x.pathname + x.search + x.hash;
        if (x.origin === O) return x.pathname.indexOf(I + '/proxy/') === 0 ? u : P + rest;
        if (x.origin === B) return P + rest;
        if (cross) return I + '/proxy/' + hex(x.origin) + rest;
      } catch (e) { /* leave as is */ }
    }
    return u;
  }

  // The page must see its real path (SPA routers read location.pathname).
  function real(u) {
    if (u == null) return u;
    if (u instanceof URL) u = u.href;
    if (typeof u !== 'string') return u;
    if (/^https?:\/\//i.test(u)) {
      try { var x = new URL(u); if (x.origin === O || x.origin === B) u = x.pathname + x.search + x.hash; } catch (e) {}
    }
    if (u.indexOf(P + '/') === 0) u = u.slice(P.length);
    return u;
  }
  try { history.replaceState(history.state, '', R + location.hash); } catch (e) {}

  var push = history.pushState, rep = history.replaceState;
  history.pushState = function (s, t, u) { return push.call(this, s, t, real(u)); };
  history.replaceState = function (s, t, u) { return rep.call(this, s, t, real(u)); };

  var f = window.fetch;
  window.fetch = function (input, init) {
    if (typeof input === 'string' || input instanceof URL) input = fix(input, true);
    else if (input && input.url) {
      var nu = fix(input.url, true);
      if (nu !== input.url) input = new Request(nu, input);
    }
    return f.call(this, input, init);
  };

  var xo = XMLHttpRequest.prototype.open;
  XMLHttpRequest.prototype.open = function (m, u) {
    arguments[1] = fix(u, true);
    return xo.apply(this, arguments);
  };

  if (window.EventSource) {
    var E = window.EventSource;
    window.EventSource = function (u, c) { return new E(fix(u, true), c); };
    window.EventSource.prototype = E.prototype;
  }

  // WebSocket: same-origin / upstream / other hosts all go through the proxy relay.
  var WS = window.WebSocket;
  function wsfix(u) {
    try {
      var x = new URL(typeof u === 'string' ? u : String(u), O);
      if (x.protocol === 'http:' || x.protocol === 'https:') x.protocol = x.protocol === 'https:' ? 'wss:' : 'ws:';
      var own = location.protocol === 'https:' ? 'wss://' : 'ws://', rest = x.pathname + x.search;
      var bh = new URL(B).host;
      if (x.host === location.host) return own + location.host + (x.pathname.indexOf(I + '/proxy/') === 0 ? rest : P + rest);
      if (x.host === bh) return own + location.host + P + rest;
      var up = (x.protocol === 'wss:' ? 'https://' : 'http://') + x.host;
      return own + location.host + I + '/proxy/' + hex(up) + rest;
    } catch (e) { return u; }
  }
  window.WebSocket = function (u, p) { return p === undefined ? new WS(wsfix(u)) : new WS(wsfix(u), p); };
  window.WebSocket.prototype = WS.prototype;
  ['CONNECTING', 'OPEN', 'CLOSING', 'CLOSED'].forEach(function (k) { window.WebSocket[k] = WS[k]; });

  // Navigations done by page code (location.href = '/x', ...) that would leave the prefix.
  if (window.navigation && navigation.addEventListener) {
    navigation.addEventListener('navigate', function (e) {
      if (!e.cancelable || e.hashChange || e.destination.sameDocument || e.downloadRequest != null) return;
      try {
        var d = new URL(e.destination.url);
        var own = d.origin === O && d.pathname.indexOf(I + '/proxy/') !== 0;
        if (own || d.origin === B) {
          if (e.formData) return; // cannot replay form bodies
          e.preventDefault();
          location.assign(P + d.pathname + d.search + d.hash);
        }
      } catch (x) {}
    });
  }

  var wo = window.open;
  window.open = function (u, n, s) { return wo.call(this, u ? fix(u, true) : u, n, s); };

  var URL_ATTRS = { src: 1, href: 1, action: 1, poster: 1, data: 1, formaction: 1 };
  var sa = Element.prototype.setAttribute;
  Element.prototype.setAttribute = function (n, v) {
    if (URL_ATTRS[String(n).toLowerCase()] && typeof v === 'string') v = fix(v, false);
    return sa.call(this, n, v);
  };

  function hookProp(proto, name) {
    var d = proto && Object.getOwnPropertyDescriptor(proto, name);
    if (!d || !d.set) return;
    Object.defineProperty(proto, name, {
      get: d.get, enumerable: d.enumerable, configurable: true,
      set: function (v) { d.set.call(this, fix(v, false)); },
    });
  }
  [['HTMLImageElement', 'src'], ['HTMLScriptElement', 'src'], ['HTMLLinkElement', 'href'],
    ['HTMLAnchorElement', 'href'], ['HTMLIFrameElement', 'src'], ['HTMLSourceElement', 'src'],
    ['HTMLMediaElement', 'src'], ['HTMLVideoElement', 'poster'], ['HTMLFormElement', 'action'],
    ['HTMLEmbedElement', 'src'], ['HTMLObjectElement', 'data'], ['HTMLTrackElement', 'src'],
  ].forEach(function (p) { hookProp(window[p[0]] && window[p[0]].prototype, p[1]); });

  // Service workers would register under the wrong scope; sites work without them.
  try {
    if (navigator.serviceWorker) {
      Object.defineProperty(navigator.serviceWorker, 'register', {
        value: function () { return Promise.reject(new Error('service workers are disabled in webdesk')); },
      });
    }
  } catch (e) {}

  // A <base> tag makes "#anchor" links point at the base URL: handle them locally.
  document.addEventListener('click', function (e) {
    var a = e.target && e.target.closest && e.target.closest('a[href^="#"]');
    if (!a || e.defaultPrevented || e.button !== 0) return;
    var id = a.getAttribute('href').slice(1);
    e.preventDefault();
    if (!id) { window.scrollTo(0, 0); return; }
    try { location.hash = id; } catch (x) {}
    var t = document.getElementById(decodeURIComponent(id)) || document.getElementsByName(decodeURIComponent(id))[0];
    if (t && t.scrollIntoView) t.scrollIntoView();
  }, true);
})(__P__, __B__, __R__, __I__);
