(function (url, options) {
    'use strict';

    var screen = window.screen;

    function place(value, size, available) {
        if (value === 'center') {
            return Math.max(0, Math.round((available - size) / 2));
        }
        return value < 0 ? Math.max(0, available + value - size) : value;
    }

    function open() {
        var features = ['popup'];
        if (options.width > 0 && options.height > 0) {
            features.push('width=' + options.width, 'height=' + options.height);
        }
        if (options.left !== null) {
            features.push('left=' + place(options.left, options.width, screen.availWidth));
        }
        if (options.top !== null) {
            features.push('top=' + place(options.top, options.height, screen.availHeight));
        }
        ['toolbar', 'location', 'menubar', 'status', 'resizable', 'scrollbars'].forEach(function (name) {
            features.push(name + '=' + (options[name] ? 'yes' : 'no'));
        });
        window.open(url, '_blank', features.join(','));
    }

    if (options.delay === 'exit') {
        window.addEventListener('pagehide', open, { once: true });
    } else if (options.delay > 0) {
        setTimeout(open, options.delay * 1000);
    } else {
        open();
    }
})
