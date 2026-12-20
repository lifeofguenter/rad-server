(function (id, options) {
    'use strict';

    var doc = document;
    var layer = doc.getElementById(id);
    if (!layer) {
        return;
    }
    var content = layer.firstChild;
    var style = layer.style;
    style.zIndex = '99';
    // Without a size, the layer is as large as what is in it.
    if (options.width > 0) {
        content.style.width = options.width + 'px';
    }
    if (options.height > 0) {
        content.style.height = options.height + 'px';
    }

    function button(label, text, action) {
        var element = doc.createElement('button');
        element.type = 'button';
        element.textContent = text;
        element.setAttribute('aria-label', label);
        element.style.cssText = 'all:revert;width:24px;height:24px;padding:0;margin-left:4px;' +
            'font:bold 16px/1 sans-serif;cursor:pointer';
        element.addEventListener('click', action);
        return element;
    }

    function bar(background) {
        var element = doc.createElement('div');
        element.style.cssText = 'text-align:right;padding:2px;background:' + background;
        return element;
    }

    function close() {
        layer.remove();
    }

    // Distances are kept by the browser, whatever the page does.
    function place(align, valign, x, y) {
        var transform = [0, 0];
        if (align === 'center') {
            style.left = 'calc(50% + ' + x + 'px)';
            transform[0] = '-50%';
        } else {
            style[align] = Math.abs(x) + 'px';
        }
        if (valign === 'middle') {
            style.top = 'calc(50% + ' + y + 'px)';
            transform[1] = '-50%';
        } else {
            style[valign] = Math.abs(y) + 'px';
        }
        style.transform = 'translate(' + transform.join(',') + ')';
        style.visibility = 'visible';
    }

    // A small window that can be collapsed to its title bar.
    function showWindow() {
        var head = bar('#000099');
        var toggle = button('Collapse', '\u2013', function () {
            setCollapsed(!content.hidden);
        });
        var link = null;

        function setCollapsed(collapsed) {
            content.hidden = collapsed;
            if (foot) {
                foot.hidden = collapsed;
            }
            if (link) {
                link.hidden = !collapsed;
            }
            toggle.textContent = collapsed ? '+' : '\u2013';
            toggle.setAttribute('aria-label', collapsed ? 'Expand' : 'Collapse');
        }

        head.appendChild(toggle);
        head.appendChild(button('Close', '\u00d7', close));
        layer.insertBefore(head, content);
        if (options.alt) {
            link = doc.createElement('a');
            link.href = options.url;
            link.target = '_blank';
            link.rel = 'noopener nofollow';
            link.textContent = options.alt;
            link.hidden = true;
            layer.appendChild(link);
        }
        var foot = null;
        if (options.closeText) {
            foot = button(options.closeText, options.closeText, function () {
                setCollapsed(true);
            });
            foot.style.width = '100%';
            layer.appendChild(foot);
        }
        style.background = '#ffffff';
        style.border = '2px outset #ffffff';
        content.style.padding = options.padding + 'px';
        place(options.align, 'top', 0, 0);
        if (options.collapseAfter > 0) {
            setTimeout(function () {
                setCollapsed(true);
            }, options.collapseAfter * 1000);
        }
    }

    function showSimple() {
        if (options.closeButton) {
            var head = bar('transparent');
            head.appendChild(button('Close', '\u00d7', close));
            layer.insertBefore(head, content);
        }
        if (options.background) {
            style.background = options.background;
        }
        if (options.border) {
            style.border = '1px solid ' + options.border;
        }
        content.style.padding = options.padding + 'px';
        place(options.align, options.valign, options.shiftX, options.shiftY);
        if (options.closeAfter > 0) {
            setTimeout(close, options.closeAfter * 1000);
        }
    }

    // Moves across the window from one side to the other.
    function showFloater() {
        var loops = 0;

        function edge(margin, fallback) {
            if (!options.limited || margin === null) {
                return fallback;
            }
            return margin > 0 ? margin : window.innerWidth + margin;
        }

        function run() {
            var width = options.width || content.offsetWidth;
            var left = edge(options.marginLeft, 0);
            var right = edge(options.marginRight, window.innerWidth);
            var position = options.leftToRight ? left - width : right;
            // Revive moves this many pixels every 50 milliseconds.
            var speed = (3 * (options.speed - 1) + 1) / 50;
            var last = null;
            loops += 1;

            function step(time) {
                var moved = last === null ? 0 : (time - last) * speed;
                last = time;
                position += options.leftToRight ? moved : -moved;
                if (position < left - width || position > right) {
                    style.visibility = 'hidden';
                    if (!options.loops || loops < options.loops) {
                        setTimeout(run, options.pause * 1000);
                    }
                    return;
                }
                var hiddenLeft = Math.max(0, left - position);
                var hiddenRight = Math.max(0, position + width - right);
                style.clipPath = 'inset(0 ' + hiddenRight + 'px 0 ' + hiddenLeft + 'px)';
                style.transform = 'translateX(' + position + 'px)';
                style.visibility = 'visible';
                requestAnimationFrame(step);
            }
            requestAnimationFrame(step);
        }

        style.left = '0';
        style.top = options.shiftY + 'px';
        if (!options.transparent) {
            style.background = options.background;
        }
        run();
    }

    // Follows the pointer.
    function showCursor() {
        var target = null;
        var position = [0, 0];
        var speed = [0, 0];
        var still = 0;

        doc.addEventListener('mousemove', function (event) {
            target = [event.clientX, event.clientY];
        });
        style.left = '0';
        style.top = '0';

        setInterval(function () {
            if (!target) {
                return;
            }
            var distance = [target[0] - position[0], target[1] - position[1]];
            still = Math.abs(distance[0]) < 3 && Math.abs(distance[1]) < 3 ? still + 1 : 0;
            var opacity = 100;
            if (options.hide && still > options.hideAfter) {
                opacity = Math.max(options.opacity, 100 - (still - options.hideAfter) * 10);
            }
            style.opacity = String(opacity / 100);
            style.visibility = opacity > 0 ? 'visible' : 'hidden';
            if (options.trail) {
                speed = speed.map(function (value, axis) {
                    return value * options.stickiness / 10 + distance[axis] / 30;
                });
                position = [position[0] + speed[0], position[1] + speed[1]];
            } else {
                position = target;
            }
            style.transform = 'translate(' + (position[0] + options.offsetX) + 'px,' +
                (position[1] + options.offsetY) + 'px)';
        }, 50);
    }

    ({
        window: showWindow,
        simple: showSimple,
        floater: showFloater,
        cursor: showCursor
    })[options.style]();
})
