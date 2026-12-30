'use strict'
// 谱架：在程序里打开 Guitar Pro 谱，边看边播，打开时顺便换上它的音色。用 alphaTab 显示和播放。
{
  window.playing = () => tab && tab.score
  const box = $('#practice'), play = $('#play'), sheet = $('#sheet')
  let tab = null, engine = null, books = []
  const pressed = b => b.getAttribute('aria-pressed') === 'true'
  const time = t => { const ms = Math.max(0, t); return `${Math.floor(ms / 60000)}:${String(Math.floor(ms / 1000) % 60).padStart(2, '0')}` }
  const guard = f => { try { return f() } catch (e) { console.error(e) } }

  function loadEngine() {
    return engine ||= new Promise((done, fail) => document.head.append(el('script', { src: 'vendor/alphatab.js', onload: () => done(window.alphaTab), onerror: () => { engine = null; fail(Error('播放组件没加载上')) } })))
  }
  function drawShelf() {
    const words = $('#scoreSearch').value.toLowerCase().split(/\s+/).filter(Boolean)
    const hits = books.map((b, i) => ({ ...b, i })).filter(b => words.every(w => `${b.place} ${b.name}`.toLowerCase().includes(w))).sort((a, b) => b.tones - a.tones)
    $('#shelf').replaceChildren(...(hits.length ? hits.map(b => el('li', {}, el('button', { title: `${b.place}\n${b.name}`, onclick: () => open(b) },
      el('b', { textContent: b.name.replace(/\.\w+$/, '') }), el('small', { textContent: [b.tones && '♪ 有音色', b.locked && '🔒 用 Guitar Pro 打开', b.place.replaceAll('\\', ' / ')].filter(Boolean).join(' · ') }))))
      : [el('li', { className: 'empty', textContent: books.length ? '没有这份谱，换个词试试。' : '还没有谱。点右上角选一个放 Guitar Pro 谱的文件夹。' })]))
  }
  function view(name) {
    const reading = name === 'sheet'
    $('#shelf').hidden = reading; sheet.hidden = $('#player').hidden = $('#toShelf').hidden = !reading
    $('#scoreSearch').hidden = $('#shelfDir').hidden = reading; if (!reading) $('#scoreTitle').textContent = '谱架'
  }
  async function shelf() {
    close(); view('shelf'); box.hidden = false; miniStage(true)
    const r = await run('scores'); if (!r) return
    books = r.scores; $('#shelfDir').textContent = r.folder ? '换文件夹' : '选文件夹'; $('#shelfDir').title = r.folder || ''; drawShelf(); $('#scoreSearch').focus()
  }
  function close() { companion.close(); club.state(false); $('#mini').classList.remove('playing'); if (tab) { const old = tab; tab = null; guard(() => old.destroy()); $('#tab').replaceChildren() } }

  async function open(book) {
    if (book.locked) { if (await run('open_score', book.i, true)) toast('这份谱作者加了锁，已用 Guitar Pro 打开'); return }
    close(); view('sheet'); $('#scoreTitle').textContent = book.name.replace(/\.\w+$/, ''); play.disabled = true; play.textContent = '加载中…'; $('#clock').textContent = '0:00 / 0:00'
    for (const id of ['mute', 'loop', 'click', 'countIn']) $('#' + id).setAttribute('aria-pressed', 'false')
    $('#speed').value = '1'; $('#sourceRow').hidden = true; $('#track').replaceChildren()
    run('open_score', book.i)
    let at, data
    try {
      at = await loadEngine()
      const reply = await fetch('score/' + book.i); if (!reply.ok) throw Error('读不到这份谱')
      data = new Uint8Array(await reply.arrayBuffer())
    } catch (e) { toast(e.message); return shelf() }
    if (sheet.hidden) return
    const here = name => new URL('vendor/' + name, location.href).href
    const mine = tab = new at.AlphaTabApi($('#tab'), {
      core: { scriptFile: here('alphatab.js'), smuflFontSources: new Map([[at.FontFileFormat.Woff2, here('Bravura.woff2')]]), logLevel: at.LogLevel.Warning },
      display: { scale: .95 },
      player: { playerMode: at.PlayerMode.EnabledAutomatic, soundFont: here('sonivox.sf3'), scrollElement: sheet, scrollOffsetY: -30 },
    })
    let first = 0 // 先看吉他轨
    const on = (event, f) => event.on(arg => { if (tab === mine) f(arg) })
    on(mine.error, e => { console.error(e); toast('这份谱打不开：' + (e.message || e)); shelf() })
    on(mine.playerFinished, () => { if (!mine.isLooping) { club.state(false); companion.finish() } })
    on(mine.scoreLoaded, score => {
      companion.open($('#scoreTitle').textContent)
      $('#track').replaceChildren(...score.tracks.map((t, i) => el('option', { value: i, textContent: `${i + 1}. ${t.name}`, selected: i === first })))
      $('#sourceRow').hidden = !score.backingTrack; $('#source').value = '3'; sound()
    })
    on(mine.playerReady, () => { play.disabled = false; play.textContent = '▶ 播放'; mine.masterVolume = +$('#volume').value })
    on(mine.playedBeatChanged, beat => { if (beat?.voice?.bar?.staff?.track?.index === +$('#track').value) club.beat(beat) })
    on(mine.playerStateChanged, e => { companion.play(e.state === 1); club.state(e.state === 1); $('#mini').classList.toggle('playing', e.state === 1); $('#mini').style.setProperty('--beat', `${60 / ((mine.score && mine.score.tempo) || 120) / mine.playbackSpeed}s`); play.textContent = e.state === 1 ? '⏸ 暂停' : '▶ 播放' })
    on(mine.playerPositionChanged, e => { companion.position(e,mine.isLooping); $('#clock').textContent = `${time(e.currentTime)} / ${time(e.endTime)}` })
    try {
      const score = at.importer.ScoreLoader.loadScoreFromBytes(data, mine.settings), guitar = score.tracks.findIndex(t => t.playbackInfo.program >= 24 && t.playbackInfo.program <= 31)
      first = Math.max(0, guitar); mine.renderScore(score, [first])
    } catch (e) { console.error(e); toast('这份谱打不开'); shelf() }
  }
  // 原声伴奏是一整条录音，没法单独关掉一轨，也没有节拍器
  function sound() { const real = !$('#sourceRow').hidden && $('#source').value === '3'; for (const id of ['mute', 'click', 'countIn']) { $('#' + id).disabled = real } }
  const toggle = (id, f) => { $('#' + id).onclick = e => { const b = e.currentTarget, now = !pressed(b); if (!tab || !tab.score) return; b.setAttribute('aria-pressed', now); guard(() => f(now)) } }

  $('#practiceOpen').onclick = shelf; $('#toShelf').onclick = shelf
  $('#toStage').onclick = () => { close(); box.hidden = true; miniStage(false); run('close_score') }
  $('#scoreSearch').oninput = drawShelf
  $('#shelfDir').onclick = async () => { const r = await run('pick_scores'); if (r) { showFollow(r); shelf() } }
  $('#speed').append(...[.4, .5, .6, .7, .75, .8, .9, 1, 1.1, 1.25].map(v => el('option', { value: v, textContent: Math.round(v * 100) + '%', selected: v === 1 })))
  $('#speed').onchange = e => { if (tab) { tab.playbackSpeed = +e.target.value; $('#mini').style.setProperty('--beat', 60 / (tab.score?.tempo || 120) / tab.playbackSpeed + 's') } }
  $('#volume').oninput = e => { if (tab) tab.masterVolume = +e.target.value }
  $('#track').onchange = e => { if (!tab) return; club.state($('#mini').classList.contains('playing')); const t = tab.score.tracks; tab.changeTrackMute(t, false); tab.renderTracks([t[+e.target.value]]); if (pressed($('#mute'))) tab.changeTrackMute([t[+e.target.value]], true) }
  $('#source').onchange = e => { if (!tab) return; tab.pause(); play.disabled = true; play.textContent = '加载中…'; tab.settings.player.playerMode = +e.target.value; tab.updateSettings(); sound(); if (tab.isReadyForPlayback) { play.disabled = false; play.textContent = '▶ 播放' } }
  toggle('mute', now => tab.changeTrackMute([tab.score.tracks[+$('#track').value]], now))
  toggle('loop', now => { tab.isLooping = now })
  toggle('click', now => { tab.metronomeVolume = now ? 1 : 0 })
  toggle('countIn', now => { tab.countInVolume = now ? 1 : 0 })
  play.onclick = () => tab && tab.playPause()
  $('#rewind').onclick = () => { if (tab) { tab.tickPosition = tab.playbackRange ? tab.playbackRange.startTick : 0; if (!tab.playbackRange) sheet.scrollTop = 0 } }
  addEventListener('keydown', e => {
    if (box.hidden || sheet.hidden || e.code !== 'Space' || /^(INPUT|TEXTAREA|SELECT)$/.test(e.target.tagName) || $('dialog[open]')) return
    e.preventDefault(); if (!play.disabled) play.onclick()
  })
}
