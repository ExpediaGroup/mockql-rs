// Give each character a place on the timeline without changing the code's layout.
function traceTyping(code, start, duration) {
    const walker = document.createTreeWalker(code, NodeFilter.SHOW_TEXT);
    const nodes = [];
    while (walker.nextNode()) nodes.push(walker.currentNode);

    const keys = [];
    let time = 0;
    for (const node of nodes) {
        const fragment = document.createDocumentFragment();
        for (const char of node.data) {
            if (/\s/.test(char)) {
                fragment.append(char);
                time += char === '\n' ? 7 : 0.6;
            } else {
                const key = document.createElement('span');
                key.textContent = char;
                fragment.append(key);
                keys.push({ key, time });
                time += /[,;({]/.test(char) ? 2 : 1;
            }
        }
        node.replaceWith(fragment);
    }
    for (const entry of keys) entry.time = start + duration * entry.time / time;
    let visible = keys.length;
    return tick => {
        const before = visible;
        while (visible && keys[visible - 1].time > tick) {
            keys[--visible].key.classList.add('untyped');
        }
        while (visible < keys.length && keys[visible].time <= tick) {
            keys[visible++].key.classList.remove('untyped');
        }
        if (before === visible) return false;
        keys[before - 1]?.key.classList.remove('trace-caret');
        if (visible && visible < keys.length) keys[visible - 1].key.classList.add('trace-caret');
        return true;
    };
}

// Synthesize a short mechanical tap and a softer pop for returned values.
function traceSounds(context) {
    function sample(seconds, wave) {
        const buffer = context.createBuffer(1, seconds * context.sampleRate, context.sampleRate);
        const samples = buffer.getChannelData(0);
        for (let i = 0; i < samples.length; i++) samples[i] = wave(i / context.sampleRate);
        return buffer;
    }

    // Round off the attack and keep the low knock louder than the key noise.
    let noise = 0;
    const tap = sample(0.055, t => {
        noise += (Math.random() * 2 - 1 - noise) * Math.min(1, 3900 / context.sampleRate);
        const knock = Math.sin(2 * Math.PI * (210 - 1800 * t) * t);
        return (noise * 0.14 + knock * 0.056) * Math.min(1, t * 900) * Math.exp(-150 * t);
    });
    const pop = sample(0.09, t =>
        0.03 * Math.sin(2 * Math.PI * (420 + 1900 * t) * t) * Math.exp(-72 * t)
    );
    let nextTap = 0;
    return result => {
        // Overlapping lanes and slow frames should never produce a burst of taps.
        if (!result && context.currentTime < nextTap) return;
        nextTap = context.currentTime + 0.048 + Math.random() * 0.047;
        const source = context.createBufferSource();
        source.buffer = result ? pop : tap;
        source.playbackRate.value = result ? 1 : 0.82 + Math.random() * 0.38;
        const volume = context.createGain();
        volume.gain.value = result ? 1 : 0.48 + Math.random() * 0.48;
        source.connect(volume);
        volume.connect(context.destination);
        source.start();
    };
}

// Illustrative timing for the two ways to build the same request.
document.querySelectorAll('.schema-trace').forEach(figure => {
    const controls = figure.querySelector('.trace-controls');
    const play = controls.querySelector('.trace-play');
    const replay = controls.querySelector('.trace-replay');
    const sound = controls.querySelector('.trace-sound');
    const slider = controls.querySelector('input');
    const events = [...figure.querySelectorAll('[data-at]')];
    const lanes = [...figure.querySelectorAll('section')].map(section => ({
        section,
        calls: [...section.querySelectorAll('li')],
        count: section.querySelector('.trace-count'),
        done: Number(section.querySelector('li:last-child samp').dataset.at),
    }));
    const typing = lanes[0].calls.map(call =>
        traceTyping(call.querySelector('code'), Number(call.dataset.at) + 1, 9)
    );
    typing.push(traceTyping(figure.querySelector('.trace-script'), 3, 63));
    typing.push(traceTyping(figure.querySelector('.trace-query'), 72, 27));
    typing.push(traceTyping(figure.querySelector('.trace-variables'), 100, 11));

    const end = Number(slider.max);
    const maxCalls = Math.max(...lanes.map(lane => lane.calls.length));
    const reduced = matchMedia('(prefers-reduced-motion: reduce)');
    let position = end;
    let frame;
    let audio, cue;
    let muted = false;

    function updateSound() {
        const silent = muted || audio?.state === 'suspended';
        sound.classList.toggle('muted', silent);
        sound.setAttribute('aria-label', silent ? 'Unmute sound' : 'Mute sound');
    }

    async function enableAudio() {
        if (sound.hidden || muted) return;
        try {
            audio ??= new AudioContext();
            cue ??= traceSounds(audio);
            if (audio.state === 'suspended') {
                updateSound();
                await audio.resume();
            }
            updateSound();
        } catch {
            if (audio?.state !== 'suspended') sound.hidden = true;
        }
    }

    function draw(tick, playing = false) {
        slider.value = tick;
        slider.setAttribute('aria-valuetext', Math.round(tick / end * 100) + '%');
        let result = false;
        let typed = false;
        for (const event of events) {
            const at = Number(event.dataset.at);
            event.classList.toggle('pending', tick < at);
            if (event.tagName === 'SAMP' && position < at && tick >= at) result = true;
        }
        for (const reveal of typing) {
            if (reveal(tick)) typed = true;
        }
        if (playing && !muted && audio?.state === 'running' && (typed || result)) cue?.(result);
        for (const { section, calls, count, done } of lanes) {
            const n = calls.filter(call => !call.classList.contains('pending')).length;
            const label = n + (n === 1 ? ' tool call' : ' tool calls');
            if (count.textContent !== label) count.textContent = label;
            const fill = Math.min(tick / done, 1) * calls.length / maxCalls;
            section.style.setProperty('--fill', fill * 100 + '%');
        }
        position = tick;
    }

    function pause() {
        cancelAnimationFrame(frame);
        frame = undefined;
        play.setAttribute('aria-label', 'Play comparison');
        figure.classList.remove('playing');
    }

    function start() {
        pause();
        enableAudio();
        if (position === end) draw(0);
        play.setAttribute('aria-label', 'Pause comparison');
        figure.classList.add('playing');
        const origin = performance.now() - position * 100;
        function advance(now) {
            draw(Math.min(end, Math.max(position, (now - origin) / 100)), true);
            if (position === end) pause();
            else frame = requestAnimationFrame(advance);
        }
        frame = requestAnimationFrame(advance);
    }

    function restart() {
        draw(0);
        start();
    }

    play.addEventListener('click', () => frame === undefined ? start() : pause());
    replay.addEventListener('click', restart);
    slider.addEventListener('input', () => { pause(); draw(slider.valueAsNumber); });
    controls.hidden = false;

    sound.hidden = !window.AudioContext;
    sound.addEventListener('click', () => {
        muted = !muted && audio?.state !== 'suspended';
        if (muted) updateSound();
        else enableAudio();
    });
    // Browsers may hold autoplay until a gesture. Never queue missed keystrokes.
    function unlock(event) {
        if (frame !== undefined && audio?.state === 'suspended' && !sound.contains(event.target)) enableAudio();
    }
    document.addEventListener('click', unlock);
    document.addEventListener('keydown', unlock);

    function finish() {
        pause();
        draw(end);
    }
    window.addEventListener('beforeprint', finish);
    reduced.addEventListener('change', finish);
    document.addEventListener('visibilitychange', () => {
        if (document.hidden) pause();
    });
    if (!reduced.matches && 'IntersectionObserver' in window) {
        let firstView = true;
        const threshold = Math.min(0.45, window.innerHeight * 0.7 / figure.offsetHeight);
        const observer = new IntersectionObserver(([entry]) => {
            if (!entry.isIntersecting) pause();
            if (firstView && entry.intersectionRatio >= threshold) {
                firstView = false;
                if (!reduced.matches && position === end && !document.hidden) start();
            }
        }, { threshold: [0, threshold] });
        observer.observe(figure);
    }
});

// Read the same results that readers can inspect without JavaScript.
document.querySelectorAll('.agent-plot').forEach(plot => {
    const tables = document.querySelectorAll('#codemode-agent-results tbody');
    const [metric, model] = plot.querySelectorAll('select');
    const bars = plot.querySelector('.bench-bars');

    function draw() {
        const rows = [...tables[model.selectedIndex].rows].map(({ cells }) => {
            const label = cells[metric.selectedIndex + 2].textContent;
            return {
                prompt: cells[0].textContent, method: cells[1].textContent,
                label, value: parseFloat(label.replaceAll(',', '')),
            };
        });
        const success = metric.selectedIndex === 1;
        const max = success ? Number(rows[0].label.split('/')[1]) : Math.max(...rows.map(r => r.value));
        bars.replaceChildren();
        for (let i = 0; i < rows.length; i += 2) {
            const [mockql, slicer] = rows.slice(i, i + 2);
            console.assert(mockql.method === 'MockQL' && slicer.method === 'Slicer' && mockql.prompt === slicer.prompt,
                'Expected paired MockQL and Slicer results for the same prompt');
            const group = document.createElement('div');
            const title = document.createElement('strong');
            title.textContent = mockql.prompt;
            const delta = document.createElement('b');
            const diff = mockql.value - slicer.value;
            const amount = success ? Math.abs(diff) : Math.round(Math.abs(diff) / slicer.value * 100) + '%';
            const time = mockql.label.endsWith(' s');
            const change = time ? (diff > 0 ? ' higher' : ' lower') : (diff > 0 ? ' more' : ' fewer');
            delta.textContent = diff === 0 ? 'Tie' : amount + change;
            if (diff && (success ? diff < 0 : diff > 0)) delta.className = 'bench-higher-cost';
            group.append(title, delta);
            for (const row of [mockql, slicer]) {
                const line = document.createElement('div');
                const bar = document.createElement('span');
                bar.style.setProperty('--fill', row.value / max * 100 + '%');
                line.append(row.method, bar, row.label);
                group.append(line);
            }
            bars.append(group);
        }
    }

    plot.addEventListener('change', draw);
    draw();
    plot.hidden = false;
});

document.querySelectorAll('.search-plot').forEach(plot => {
    const table = document.querySelector('#codemode-search-results table');
    const rows = [...table.tBodies[0].rows];
    const input = plot.querySelector('select');
    const pair = plot.querySelector('.bench-pair');
    const matrix = plot.querySelector('.bench-matrix');
    const key = plot.querySelector('.bench-key');
    const net = plot.querySelector('.bench-net');
    for (const row of rows) input.add(new Option(row.cells[0].textContent));

    function draw() {
        pair.replaceChildren();
        matrix.replaceChildren();
        key.replaceChildren();
        const cells = rows[input.selectedIndex].cells;
        const [, mockql, slicer, both, mockqlOnly, slicerOnly] = Array.from(cells, cell => Number(cell.textContent));
        console.assert(mockql === both + mockqlOnly && slicer === both + slicerOnly,
            'Search totals must match the paired outcomes');
        const gain = mockql - slicer;
        net.textContent = `${gain} more complete searches with MockQL`;
        for (let i = 1; i < cells.length; i++) {
            const item = document.createElement('span');
            const count = document.createElement('b');
            count.textContent = cells[i].textContent;
            item.append(table.tHead.rows[0].cells[i].textContent, count);
            if (i < 3) {
                pair.append(item);
                continue;
            }
            item.className = 'outcome-' + i;
            key.append(item);
            for (let n = 0; n < Number(count.textContent); n++) {
                const square = document.createElement('i');
                square.className = item.className;
                matrix.append(square);
            }
        }
    }

    input.addEventListener('change', draw);
    draw();
    plot.hidden = false;
});
