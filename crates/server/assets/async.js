(function (doc, win) {
    'use strict';

    var ID = '__ID__';
    var URL_ASYNC = '__URL__';
    var ATTR = 'data-reoxide-';
    var all = win.reoxideAsync = win.reoxideAsync || {};

    if (Object.prototype.hasOwnProperty.call(all, ID)) {
        return;
    }

    var prefix = 'reoxide-' + Object.keys(all).length + '-';
    var sequence = 0;
    // What the browser reports about itself, once it has.
    var hints = null;

    var reoxide = all[ID] = {
        // Page code can cancel the start by setting event.detail.start to false.
        start: function (event) {
            if (event.detail && event.detail.start === false) {
                return;
            }
            reoxide.removeEventListener('start', reoxide.start);
            reoxide.dispatchEvent('refresh');
        },

        refresh: function () {
            var request = detect();
            if (request.zones.length) {
                ask(function (found) {
                    load(request, found);
                });
            }
        },

        addEventListener: function (name, callback) {
            doc.addEventListener(eventName(name), callback);
        },

        removeEventListener: function (name, callback) {
            doc.removeEventListener(eventName(name), callback);
        },

        dispatchEvent: function (name, detail) {
            doc.dispatchEvent(new CustomEvent(eventName(name), { detail: detail || {} }));
        }
    };

    function eventName(name) {
        return 'reoxide-' + ID + '-' + name;
    }

    // Finds the tags that are still empty. Their other attributes become request parameters.
    function detect() {
        var request = { zones: [], params: {} };
        doc.querySelectorAll('ins[' + ATTR + 'id="' + ID + '"]').forEach(function (tag) {
            if (!tag.hasAttribute(ATTR + 'seq')) {
                tag.setAttribute(ATTR + 'seq', String(sequence));
                tag.id = prefix + sequence;
                sequence += 1;
            }
            if (!tag.hasAttribute(ATTR + 'zoneid') || tag.getAttribute(ATTR + 'loaded')) {
                return;
            }
            tag.setAttribute(ATTR + 'loaded', '1');
            Array.prototype.forEach.call(tag.attributes, function (attribute) {
                if (attribute.name.indexOf(ATTR) !== 0) {
                    return;
                }
                var name = attribute.name.slice(ATTR.length);
                if (name === 'zoneid') {
                    request.zones[Number(tag.getAttribute(ATTR + 'seq'))] = attribute.value;
                } else if (['id', 'seq', 'loaded', 'srcdoc'].indexOf(name) < 0) {
                    request.params[name] = attribute.value;
                }
            });
        });
        return request;
    }

    // Chromium browsers keep the versions of themselves and of the system out of the user agent,
    // but tell them when asked. Rules on browsers and systems compare these.
    function ask(callback) {
        var agent = win.navigator.userAgentData;
        if (hints || !agent || !agent.getHighEntropyValues) {
            callback(hints || {});
            return;
        }
        var waiting = true;
        function answer(found) {
            if (waiting) {
                waiting = false;
                callback(found);
            }
        }
        // Ads do not wait long for them, and the next refresh takes them if they come later.
        setTimeout(function () {
            answer({});
        }, 250);
        agent.getHighEntropyValues(['platformVersion', 'fullVersionList']).then(function (values) {
            hints = {
                uap: values.platform || '',
                uapv: values.platformVersion || '',
                uafv: (values.fullVersionList || []).map(function (brand) {
                    return brand.brand + '/' + brand.version;
                }).join(';')
            };
            answer(hints);
        }, function () {
            hints = {};
            answer(hints);
        });
    }

    function load(request, found) {
        var data = request.params;
        Object.keys(found).forEach(function (name) {
            if (found[name]) {
                data[name] = found[name];
            }
        });
        data.zones = request.zones.join('|');
        data.prefix = prefix;
        data.loc = doc.location.href;
        if (doc.referrer) {
            data.referer = doc.referrer;
        }
        reoxide.dispatchEvent('send', data);
        var query = Object.keys(data).map(function (name) {
            return encodeURIComponent(name) + '=' + encodeURIComponent(data[name]);
        });
        var xhr = new XMLHttpRequest();
        xhr.onload = function () {
            if (xhr.status === 200) {
                show(JSON.parse(xhr.responseText));
            }
        };
        xhr.open('GET', URL_ASYNC + '?' + query.join('&'));
        xhr.withCredentials = true;
        xhr.send();
    }

    function show(ads) {
        reoxide.dispatchEvent('receive', ads);
        Object.keys(ads).forEach(function (id) {
            var tag = doc.getElementById(id);
            if (!tag) {
                return;
            }
            var ad = ads[id];
            var filled = tag.cloneNode(false);
            if (ad.iframeFriendly) {
                var frame = createFrame(ad);
                filled.appendChild(frame);
                tag.parentNode.replaceChild(filled, tag);
                fillFrame(frame, ad.html, filled.getAttribute(ATTR + 'srcdoc') === '1');
                if (!(ad.height > 0)) {
                    follow(frame);
                }
            } else {
                filled.style.textDecoration = 'none';
                filled.innerHTML = ad.html;
                runScripts(filled);
                tag.parentNode.replaceChild(filled, tag);
            }
            reoxide.dispatchEvent('loaded', { id: id, data: ad });
        });
        reoxide.dispatchEvent('completed', ads);
    }

    function createFrame(ad) {
        var frame = doc.createElement('iframe');
        frame.title = 'Advertisement';
        frame.scrolling = 'no';
        frame.frameBorder = '0';
        frame.allow = 'autoplay';
        frame.width = ad.width > 0 ? String(ad.width) : '100%';
        frame.height = String(ad.height > 0 ? ad.height : 0);
        frame.style.border = '0';
        frame.style.overflow = 'hidden';
        frame.style.verticalAlign = 'bottom';
        return frame;
    }

    function fillFrame(frame, html, useSrcdoc) {
        var page = '<!DOCTYPE html><html><head><base target="_top"><meta charset="UTF-8"></head>' +
            '<body style="margin:0;padding:0">' + html + '</body></html>';
        if (useSrcdoc) {
            frame.srcdoc = page;
            return;
        }
        var inner = frame.contentWindow.document;
        inner.open();
        inner.write(page);
        inner.close();
    }

    // Makes a frame as high as what is in it, also when that loads or grows later.
    function follow(frame) {
        var followed = null;
        // What is always higher than its frame would grow forever.
        var changes = 100;

        function fit() {
            var inner = frame.contentDocument;
            var height = inner && inner.body ? inner.documentElement.scrollHeight : 0;
            if (height > frame.clientHeight && changes > 0) {
                changes -= 1;
                frame.height = String(height);
            }
        }

        function watch() {
            var inner = frame.contentDocument;
            fit();
            if (win.ResizeObserver && inner && inner.body && inner !== followed) {
                followed = inner;
                new win.ResizeObserver(fit).observe(inner.body);
            }
        }

        frame.addEventListener('load', watch);
        watch();
    }

    // Scripts set through innerHTML do not run, so each is replaced by a copy that does.
    function runScripts(element) {
        element.querySelectorAll('script').forEach(function (script) {
            var copy = doc.createElement('script');
            Array.prototype.forEach.call(script.attributes, function (attribute) {
                copy.setAttribute(attribute.name, attribute.value);
            });
            copy.text = script.text;
            script.parentNode.replaceChild(copy, script);
        });
    }

    reoxide.addEventListener('start', reoxide.start);
    reoxide.addEventListener('refresh', reoxide.refresh);
    reoxide.dispatchEvent('init');

    function begin() {
        reoxide.dispatchEvent('start', { start: true });
    }

    if (doc.readyState === 'loading') {
        doc.addEventListener('DOMContentLoaded', begin, { once: true });
    } else {
        setTimeout(begin);
    }
})(document, window);
