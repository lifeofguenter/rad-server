(function (report, variables, code) {
    'use strict';

    var values = {};

    variables.forEach(function (variable) {
        var name = variable[0];
        if (variable[2]) {
            try {
                variable[2]();
            } catch (error) {
                console.error(error);
            }
        }
        if (variable[1]) {
            var element = document.getElementById(name);
            if (element) {
                values[name] = 'value' in element ? element.value : element.textContent;
            }
        } else if (window[name] !== undefined && window[name] !== null) {
            values[name] = String(window[name]);
        }
    });

    var names = Object.keys(values);
    if (report && names.length) {
        new Image().src = report + names.map(function (name) {
            return '&' + encodeURIComponent(name) + '=' + encodeURIComponent(values[name]);
        }).join('');
    }

    if (!code) {
        return;
    }
    // Values come from the page, so they are escaped for the place they are put in.
    code = code.replace(/\{(?:m3_tracker)?variable:(.+?)\}/g, function (match, name) {
        var value = encodeURIComponent(values[name] === undefined ? '' : values[name]);
        // It leaves these alone, but they would end a text in single quotes.
        return value.replace(/'/g, '%27');
    });
    if (document.readyState === 'loading') {
        document.write(code);
    } else {
        document.body.appendChild(document.createRange().createContextualFragment(code));
    }
})
