(function (doc, win) {
    'use strict';

    // Zones to load by name. Pages can set their own names in reoxideZones before this script.
    var zones = win.reoxideZones || __ZONES__;
    var URL_DELIVERY = '__URL__';
    // Parameters of this script, which are passed on.
    var extra = __EXTRA__;

    function common() {
        var params = { source: win.reoxideSource || '', loc: doc.location.href };
        params.cb = Math.random().toString(36).slice(2);
        if (doc.referrer) {
            params.referer = doc.referrer;
        }
        extra.forEach(function (pair) {
            params[pair[0]] = pair[1];
        });
        return params;
    }

    function writeScript(path, params) {
        var query = Object.keys(params).map(function (name) {
            return encodeURIComponent(name) + '=' + encodeURIComponent(params[name]);
        });
        doc.write('<script src="' + URL_DELIVERY + path + '?' + query.join('&amp;') + '"><\/script>');
    }

    win.reoxideOutput = {};

    win.reoxideShow = function (name) {
        if (Object.prototype.hasOwnProperty.call(win.reoxideOutput, name)) {
            doc.write(win.reoxideOutput[name]);
        }
    };

    win.reoxideShowPopup = function (name) {
        var params = common();
        params.zoneid = win.reoxideZones ? win.reoxideZones[name] : name;
        if (params.zoneid) {
            writeScript('/popup.js', params);
        }
    };

    var params = common();
    params.zones = Object.keys(zones).map(function (name) {
        return name + '=' + zones[name];
    }).join('|');
    writeScript('/page-ads.js', params);
})(document, window);
