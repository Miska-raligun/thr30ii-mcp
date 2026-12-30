'use strict'
const $ = (s, root = document) => root.querySelector(s)
const el = (tag, props = {}, ...kids) => { const n = Object.assign(document.createElement(tag), props); n.append(...kids); return n }
const pick = list => list[Math.floor(Math.random() * list.length)]

// ---- 后端 ----
async function api(method, ...args) {
  if (window.pywebview) return window.pywebview.api[method](...args)
  const reply = await fetch('/ui-api', { method: 'POST', body: JSON.stringify([method, args]) })
  if (!reply.ok) throw Error('后端没有回应')
  return reply.json()
}

const CATEGORY = { Clean: '清音', Crunch: '轻过载', Lead: '主音', 'Hi Gain': '高增益', Special: '特殊', Bass: '贝斯', Acoustic: '木吉他', Flat: '平直' }
const CHARACTER = { Modern: '现代', Boutique: '精品', Classic: '经典' }
const PARAM = { Sustain: '延音', Level: '电平', Freq: '速率', Speed: '速度', Depth: '深度', Pre: '预延迟', Feedback: '反馈', Time: '时间', Bass: '低音', Treble: '高音', Tone: '音色', Decay: '衰减', PreDelay: '预延迟' }
const GROUP = { FX1: 'THRGroupFX1Compressor', FX2: 'THRGroupFX2Effect', FX3: 'THRGroupFX3EffectEcho', FX4: 'THRGroupFX4EffectReverb' }
// 型号: [真名, 艺名, 外壳颜色]
const MODEL = {
  RedComp: ['压缩', '压路机', '#e4572e'],
  StereoSquareChorus: ['合唱', '合唱团', '#4fb3d9'], L6Flanger: ['镶边', '喷气机', '#8fb8a8'], Phaser: ['移相', '转圈圈', '#f28f3b'], BiasTremolo: ['颤音', '哆哆嗦嗦', '#6cc08b'],
  TapeEcho: ['磁带延迟', '老磁带', '#c9a15a'], L6DigitalDelay: ['数字延迟', '复读机', '#e8e2d2'],
  StandardSpring: ['弹簧混响', '弹簧床', '#7fc8bd'], LargePlate1: ['板式混响', '大铁板', '#aab4bd'], ReallyLargeHall: ['大厅混响', '大礼堂', '#e0b0a0'], SmallRoom1: ['房间混响', '浴室歌神', '#a9cfe8'],
}
const CLOTH = ['#33302e', '#22252b', '#7a4a2b', '#59606b', '#3d2b2b', '#e07b28', '#5e6b3a', '#a7a29a', '#7a3b2a', '#8a7a55', '#80662f', '#4a5a78', '#6b4a35', '#9a958c', '#b59a5a', '#5b4433', '#c9a878']

const INK = 'stroke="#1c1210" stroke-width="4" stroke-linejoin="round" stroke-linecap="round"'
const HAT = {
  Clean: `<ellipse cx="90" cy="26" rx="60" ry="14" fill="none" stroke="#1c1210" stroke-width="15"/><ellipse cx="90" cy="26" rx="60" ry="14" fill="none" stroke="#ffd94a" stroke-width="8"/>`,
  Crunch: `<g ${INK}><path d="M35 66Q30 14 90 12Q150 14 145 66Z" fill="#3f78b5"/><path d="M140 62Q186 58 190 72L36 72V62Z" fill="#2d5a8c"/><circle cx="90" cy="12" r="5" fill="#2d5a8c"/></g>`,
  Lead: `<g ${INK}><path d="M14 74Q-4 40 22 34Q20 6 52 14Q66 -8 92 8Q122 -8 134 14Q164 8 162 36Q186 46 168 74Z" fill="#f2b632"/><path d="M50 36Q60 46 52 60M92 26Q100 42 92 58M130 34Q124 46 132 60" fill="none"/></g>`,
  'Hi Gain': `<g ${INK}><path d="M30 74Q-2 48 14 4Q28 40 66 50L62 74Z" fill="#d42a22"/><path d="M150 74Q182 48 166 4Q152 40 114 50L118 74Z" fill="#d42a22"/></g>`,
  Special: `<g ${INK}><path d="M34 74L22 18L58 44L90 4L122 44L158 18L146 74Z" fill="#ffcf33"/><circle cx="90" cy="54" r="7" fill="#d42a22"/><circle cx="56" cy="58" r="5" fill="#1fa38f"/><circle cx="124" cy="58" r="5" fill="#1fa38f"/></g>`,
  Bass: `<g ${INK}><path d="M46 60L56 6H124L134 60Z" fill="#2c2426"/><path d="M50 42H130L134 60H46Z" fill="#a81f2d"/><path d="M14 64Q90 52 166 64V74H14Z" fill="#2c2426"/></g>`,
  Acoustic: `<g ${INK}><path d="M46 58Q50 10 90 10Q130 10 134 58Z" fill="#e8c46a"/><path d="M50 44H130L133 58H47Z" fill="#c2492f"/><path d="M4 66Q90 44 176 66Q160 78 90 76Q20 78 4 66Z" fill="#e8c46a"/></g>`,
  Flat: `<g ${INK}><path d="M34 70Q40 18 96 14Q150 12 168 52Q140 36 142 70Z" fill="#8fb0d6"/><circle cx="170" cy="58" r="10" fill="#fff"/><path d="M28 62H148V76H28Z" fill="#fff"/></g>`,
}
const QUIPS = {
  Clean: ['我今天吃素。', '干净得能照镜子。', '弹错一个音，全场都听得见。'], Crunch: ['微微上头，刚刚好。', '嗓子有点哑，但很有故事。', '这杯七分熟。'],
  Lead: ['让一让，我要 solo 了。', '风扇呢？我头发得飘起来。', '前排的朋友，手举起来！'], 'Hi Gain': ['地板你好，地板再见。', '邻居已读，正在输入…', '我没生气，我天生这个音色。'],
  Special: ['今晚我是主角。', '请叫我陛下。', '高级货，轻点拧。'], Bass: ['没人注意我，但少了我就垮。', '低频到位，桌上的水杯先动。'],
  Acoustic: ['找把椅子，听我讲个故事。', '篝火自备，民谣我来。'], Flat: ['我没有感情，只是个音箱。', '原汁原味，没加盐。'],
}
const LINES = {
  idle: ['拨一下“连接”，我就去找音箱。', '开关关着呢，我先歇会儿。'],
  off: ['人呢？音箱开机了吗？', '我还在睡，先把音箱打开。', '手机和 iPad 的蓝牙关一下，它们老插队。'], busy: ['正在满屋子找音箱…', '喂？听得到吗？'], ok: ['来了来了，开演！', '连上了，手可以痒了。'],
  hot: ['烫烫烫烫烫！', '再拧下去我要申报烟花了。', '这不是失真，这是失控。'], loud: ['物业的电话要存一下吗？', '楼下的狗开始跟唱了。'], mute: ['主音量是 0，我在演默剧。'], bypass: ['箱体请假了，我裸奔上岗。'],
  on: ['踩得好！', '脚感不错。', '这一脚很专业。'], offp: ['收工一个。', '好，它下班了。'], load: ['换装完毕！', '下一个节目，走起。', '这身怎么样？'], agent: ['有高人指点，我变了。', '换好了，你弹弹看。', 'AI 说这样好听，你评评理。'],
  think: ['别催，我在翻乐谱。', '让我想想他当年用的什么箱子…', '嗯…这首有点东西。', '正在脑内试音，勿扰。'], stuck: ['卡壳了，再来一次？', '这单没调成，看上面的提示。'],
}

// ---- 旋钮 ----
const knobs = new Map() // "Amp.Drive" -> 控件
function knob(unit, param, label, lo = 0, hi = 1, format = v => Math.round(v * 1000) / 10) {
  const value = el('b'), node = el('div', { className: 'knob', tabIndex: 0, title: `${label}：上下拖动或滚轮，按住 Shift 微调；点数字可以直接输入` }, el('div', { className: 'dial' }), value, el('span', { textContent: label }))
  node.setAttribute('role', 'slider'); node.setAttribute('aria-label', label); node.setAttribute('aria-valuemin', format(lo)); node.setAttribute('aria-valuemax', format(hi))
  let x = 0, start = null, input = null
  const low = format(lo), span = format(hi) - low, whole = (f, fine) => fine ? f : Math.round(f * span) / span // 平时按整数走，微调才有小数
  const self = {
    node, held: 0, get value() { return lo + x * (hi - lo) },
    show(v) { x = Math.min(1, Math.max(0, (v - lo) / (hi - lo))) || 0; node.style.setProperty('--v', x); if (!input) value.textContent = format(self.value); node.setAttribute('aria-valuenow', format(self.value)) },
    set(fraction) { self.held = Date.now(); self.show(lo + Math.min(1, Math.max(0, fraction)) * (hi - lo)); queueParam(unit, param, self.value); feel() },
  }
  const edit = () => {
    if (input) return
    input = el('input', { value: format(self.value), inputMode: 'decimal', maxLength: 6 }); input.setAttribute('aria-label', label + '的数值')
    const close = save => {
      if (!input) return
      const text = input.value.normalize('NFKC').replace(/[%\s]|dB/gi, '').replace(/^[−–—]/, '-'), n = Number(text), changed = n !== format(self.value); input = null
      if (save && text && Number.isFinite(n)) { if (changed) self.set((n - low) / span); if (n < low || n > low + span) toast(`${label}只能是 ${low} 到 ${low + span}`) } else if (save && text) toast('这里只能填数字')
      self.show(self.value)
    }
    input.onblur = () => close(true)
    input.onkeydown = e => { e.stopPropagation(); if (e.isComposing) return; if (e.key === 'Enter' || e.key === 'Escape') { close(e.key === 'Enter'); node.focus() } }
    value.replaceChildren(input); input.focus(); input.select()
  }
  value.onclick = edit
  node.onpointerdown = e => { if (e.button || value.contains(e.target)) return; node.setPointerCapture(e.pointerId); start = { y: e.clientY, x }; node.classList.add('grab') }
  node.onpointermove = e => { if (!start) return; const d = (start.y - e.clientY) / (e.shiftKey ? 640 : 170); start = { y: e.clientY, x: Math.min(1, Math.max(0, start.x + d)) }; self.set(whole(start.x, e.shiftKey)) }
  node.onpointerup = node.onpointercancel = () => { start = null; node.classList.remove('grab') }
  node.addEventListener('wheel', e => { e.preventDefault(); if (!input) self.set(whole(x - Math.sign(e.deltaY || e.deltaX) * (e.shiftKey ? .01 : .03))) }, { passive: false })
  node.onkeydown = e => { if (e.key === 'Enter') { e.preventDefault(); return edit() } const step = { ArrowUp: .01, ArrowRight: .01, ArrowDown: -.01, ArrowLeft: -.01, PageUp: .1, PageDown: -.1 }[e.key]; if (step) { e.preventDefault(); self.set(whole(x + step)) } }
  self.show(lo); knobs.set(`${unit}.${param}`, self)
  return node
}
const outbox = new Map(); let sending = false
async function queueParam(unit, param, value) {
  companion.tune()
  outbox.set(`${unit}.${param}`, [unit, param, value])
  if (sending) return
  sending = true
  await new Promise(requestAnimationFrame)
  while (outbox.size) { const batch = [...outbox.values()]; outbox.clear(); for (const p of batch) await run('set_param', ...p) }
  sending = false
}

// ---- 演员 ----
const mood = { state: 'busy', category: '', cab: -1, eyes: 2, mouth: '' }
const EYES = i => i === 16 ? 0 : i <= 6 || i === 14 ? 4 : i <= 11 ? 2 : 1
function drawFace() {
  const n = EYES(mood.cab), r = n === 4 ? 40 : n === 2 ? 58 : 66, xs = n === 4 ? [80, 184, 416, 520] : n === 2 ? [150, 450] : [300]
  const cy = n === 1 ? 76 : 92, eye = (x, i) => `<g class="cone"><circle cx="${x}" cy="${cy}" r="${r}" fill="#241a17" ${INK}/><circle cx="${x}" cy="${cy}" r="${r - 9}" fill="none" stroke="#5a463c" stroke-width="3"/>
    <circle cx="${x}" cy="${cy}" r="${r * .68}" fill="#fff8e6" ${INK}/><g class="pupil"><circle cx="${x}" cy="${cy}" r="${r * .3}" fill="#1c1210"/><circle cx="${x - r * .1}" cy="${cy - r * .12}" r="${r * .09}" fill="#fff"/></g>
    <clipPath id="c${i}"><circle cx="${x}" cy="${cy}" r="${r * .68}"/></clipPath><g clip-path="url(#c${i})"><rect class="lid" x="${x - r}" y="${cy - r * .7}" width="${r * 2}" height="${r * 1.4}" fill="#c99b62" ${INK}/></g></g>
    <path class="brow" ${INK} stroke-width="9" fill="none"/>`
  const bag = `<g ${INK}><path d="M190 26L215 8L240 24L268 6L298 24L328 6L358 24L386 8L410 26V196H190Z" fill="#d8b27a"/><circle cx="256" cy="84" r="24" fill="#fff8e6"/><circle cx="344" cy="84" r="24" fill="#fff8e6"/></g><g class="pupil"><circle cx="256" cy="84" r="10"/><circle cx="344" cy="84" r="10"/></g>`
  $('#face').innerHTML = `<svg viewBox="0 0 600 200" preserveAspectRatio="xMidYMid meet">${n ? xs.map(eye).join('') : bag}<g id="mouth"></g></svg>`
  Object.assign(mood, { eyes: n, xs, r, cy, mouth: '' })
}
const MOUTH = {
  sleep: `<circle r="8" cy="4" fill="#5b1a1a" ${INK}/>`, calm: `<path d="M-34 0Q0 20 34 0" fill="none" ${INK} stroke-width="6"/>`,
  smile: `<path d="M-42 -8Q0 40 42 -8Z" fill="#7d1420" ${INK}/><path d="M-34 -5H34L30 4H-30Z" fill="#fff"/>`,
  grin: `<path d="M-52 -14H52Q48 26 0 26Q-48 26 -52 -14Z" fill="#fff" ${INK}/><path d="M-50 4H50M-28 -14V22M0 -14V26M28 -14V22" fill="none" ${INK} stroke-width="3"/>`,
  scream: `<path d="M-46 -26Q0 -40 46 -26Q58 34 0 36Q-58 34 -46 -26Z" fill="#5b0f16" ${INK}/><path d="M-36 -26Q0 -35 36 -26L33 -15H-33Z" fill="#fff"/><path d="M-24 28Q0 2 24 28Q0 38 -24 28Z" fill="#f0616a"/>`,
}
function feel() {
  const gain = knobs.get('Amp.Drive').value, master = knobs.get('Amp.Master').value
  const extra = { 'Hi Gain': .2, Special: .14, Lead: .04, Clean: -.25, Acoustic: -.4, Flat: -.4, Bass: -.2 }[mood.category] || 0
  const awake = mood.state === 'ok', heat = awake ? Math.min(1, Math.max(0, gain + extra)) : 0
  document.body.style.setProperty('--heat', heat.toFixed(3)); document.body.style.setProperty('--loud', awake ? master : 0)
  club.feel(heat, awake)
  const mouth = !awake ? 'sleep' : heat > .85 ? 'scream' : heat > .62 ? 'grin' : heat > .3 ? 'smile' : 'calm'
  if (mouth !== mood.mouth) { $('#mouth').innerHTML = MOUTH[mouth]; $('#mouth').setAttribute('transform', `translate(300 ${mood.eyes === 1 ? 170 : mood.eyes ? 152 : 146}) scale(${mood.eyes === 1 ? .72 : .95})`); mood.mouth = mouth }
  const tilt = (heat - .35) * 26
  document.querySelectorAll('#face .brow').forEach((b, i, all) => {
    const x = mood.xs[i], y = mood.cy - mood.r - (mood.eyes === 1 ? -2 : 6), w = mood.r * .62, side = all.length === 1 ? 0 : i < all.length / 2 ? 1 : -1
    b.setAttribute('d', side ? `M${x - w} ${y - side * tilt * .6}L${x + w} ${y + side * tilt * .6}` : `M${x - w} ${y - tilt * .4}Q${x} ${y + tilt * .7} ${x + w} ${y - tilt * .4}`)
  })
  $('#face').className = 'face ' + (mood.state === 'off' ? 'shut' : awake && heat < .16 ? 'half' : '')
  const zone = !awake ? '' : master < .005 ? 'mute' : heat > .9 ? 'hot' : master > .85 ? 'loud' : ''
  if (zone && zone !== mood.zone) say(LINES[zone])
  mood.zone = zone
}
let sayAt = 0
function say(lines, force = false) {
  if (!force && Date.now() - sayAt < 1500) return
  sayAt = Date.now(); const b = $('#bubble'); let line = pick(lines)
  if (lines.length > 1) while (line === b.textContent) line = pick(lines)
  b.textContent = line; b.classList.remove('pop'); void b.offsetWidth; b.classList.add('pop')
}
function hop() { const a = $('#actor'); a.classList.remove('hop'); void a.offsetWidth; a.classList.add('hop') }
addEventListener('pointermove', e => {
  document.querySelectorAll('#face .pupil').forEach(p => {
    const b = p.getBoundingClientRect(), dx = e.clientX - b.x - b.width / 2, dy = e.clientY - b.y - b.height / 2, d = Math.hypot(dx, dy) || 1, far = Math.min(1, d / 160) * (mood.r || 40) * .3
    p.style.transform = `translate(${dx / d * far}px, ${dy / d * far}px)`
  })
})
setInterval(() => { const f = $('#face'); if (mood.state !== 'ok' || document.hidden || f.classList.contains('shut')) return; f.classList.add('shut'); setTimeout(() => mood.state === 'ok' && f.classList.remove('shut'), 140) }, 4300)

// ---- 状态 -> 界面 ----
let info, presets = [], current = '', waiting = '', shownCategory = ''
function setCab(i) { if (!(i >= 0 && i < info.cabs.length)) return; $('#cabSelect').value = i; if (i === mood.cab) return; mood.cab = i; $('#cab').style.setProperty('--cloth', CLOTH[i]); drawFace(); feel(); if (i === 16) say(LINES.bypass) }
function setAmp(asset) {
  const [category, character] = (info.amps[asset] || ' / ').split(' / ')
  for (const [id, v] of [['#category', category], ['#character', character]]) for (const b of $(id).children) b.setAttribute('aria-pressed', b.dataset.v === v)
  mood.category = category; mood.character = character; $('#miniAmp').value = asset
  if (category && category !== shownCategory) { const h = $('#hat'); h.innerHTML = `<svg viewBox="0 0 180 76">${HAT[category]}</svg>`; h.classList.remove('drop'); void h.offsetWidth; h.classList.add('drop'); shownCategory = category; say(QUIPS[category]) }
}
const pedals = {}
function buildPedal(unit, models) {
  const node = el('article', { className: 'pedal' }), title = el('h3'), type = el('div', { className: 'type' }), row = el('div', { className: 'knobs' }), stomp = el('button', { className: 'stomp' })
  node.append(el('header', {}, title, el('i', { className: 'led' })), type, row, stomp)
  const chip = el('button', { textContent: { FX1: '压缩', FX2: '调制', FX3: '延迟', FX4: '混响', Gate: '降噪' }[unit], onclick: () => openChip(unit) }); chip.dataset.unit = unit; $('#chips').append(chip)
  const p = pedals[unit] = {
    node, model: null, on: false,
    power(on) { p.on = !!on; chip.classList.toggle('on', p.on); node.classList.toggle('on', p.on); stomp.textContent = p.on ? '踩一脚关' : '踩一脚开'; stomp.setAttribute('aria-pressed', p.on) },
    shape(model) {
      if (p.model === model) return
      p.model = model
      const [real, nick, color] = MODEL[model] || ['噪声门', '门卫大爷', '#b7a3c9']
      title.textContent = nick; node.style.setProperty('--c', color); chip.style.setProperty('--c', color); chip.title = `${nick}：点一下展开`
      if (models.length > 1) $('select', type).value = model; else type.textContent = real
      for (const k of [...knobs.keys()]) if (k.startsWith(unit + '.') || k === `GuitarProc.${unit}Mix`) knobs.delete(k)
      row.replaceChildren()
      if (unit === 'Gate') row.append(knob('GuitarProc', 'Thresh', '阈值 dB', -96, 0, Math.round), knob('GuitarProc', 'Decay', '释放'))
      else { if (unit !== 'FX1') row.append(knob('GuitarProc', unit + 'Mix', '混合')); for (const name of info.models[model] || []) row.append(knob(unit, name, PARAM[name])) }
    },
  }
  if (models.length > 1) { const s = el('select', { ariaLabel: '效果类型', onchange: () => { p.shape(s.value); run('model', unit, s.value) } }); s.append(...models.map(m => el('option', { value: m, textContent: MODEL[m][0] }))); type.append(s) }
  stomp.onclick = () => { p.power(!p.on); queueParam('GuitarProc', unit + 'Enable', p.on ? 1 : 0); say(p.on ? LINES.on : LINES.offp) }
  p.shape(models[0]); p.power(false); $('#board').append(node)
}
// ---- 小舞台 ----
// 看谱时大舞台被挡住，把同一套控件搬到右边，回来时再搬回去
const homes = new Map()
function move(node, to) { const mark = document.createComment(''); node.before(mark); homes.set(node, mark); to.append(node) }
function goHome(node) { const mark = homes.get(node); if (mark) { mark.replaceWith(node); homes.delete(node) } }
function openChip(unit) {
  const now = $('#miniPedal').firstChild, next = pedals[unit].node; if (now) goHome(now)
  if (now !== next) move(next, $('#miniPedal'))
  for (const c of $('#chips').children) c.setAttribute('aria-expanded', now !== next && c.dataset.unit === unit)
}
function miniStage(open) {
  if (open === !$('#mini').hidden) return
  $('#mini').hidden = !open; document.body.classList.toggle('practicing', open)
  if (open) { const s = $('#mini .ministage'); move($('#duo'), s); move($('#hat'), s); move($('#connect'), s); move($('.grille'), s); move($('#ampKnobs'), $('#mini')); $('#mini .minirow').before($('#ampKnobs')); move($('.cabpick'), $('#mini .minirow')); move($('#request'), $('#mini')) }
  else { const p = $('#miniPedal').firstChild; if (p) openChip(Object.keys(pedals).find(u => pedals[u].node === p)); [...homes.keys()].reverse().forEach(goHome) }
}
const show = (key, v) => { const k = knobs.get(key); if (k && typeof v === 'number' && Date.now() - k.held > 600) k.show(v) }
function showState(tone, volumes) {
  const amp = tone.THRGroupAmp; setAmp(amp['@asset'])
  for (const k of ['Drive', 'Master', 'Bass', 'Mid', 'Treble']) show('Amp.' + k, amp[k])
  for (const k in volumes) show('global.' + k, volumes[k])
  setCab(tone.THRGroupCab ? tone.THRGroupCab.SpkSimType : -1)
  for (const unit in GROUP) { const d = tone[GROUP[unit]]; if (!d) continue; pedals[unit].shape(d['@asset']); pedals[unit].power(d['@enabled']); show(`GuitarProc.${unit}Mix`, d['@wetDry']); for (const k in d) show(`${unit}.${k}`, d[k]) }
  const g = tone.THRGroupGate; pedals.Gate.power(g['@enabled']); show('GuitarProc.Thresh', g.Thresh); show('GuitarProc.Decay', g.Decay); feel()
}
function showStatus(state, text) {
  if (state === mood.state && state === 'busy') return
  companion.connection(state)
  const before = mood.state; mood.state = state; document.body.dataset.mood = state
  $('#status').dataset.s = state; $('#status span').textContent = text; $('#status').title = text
  if (state !== before && !(state === 'busy' && before === 'off' && Date.now() - sayAt < 8000)) say(LINES[state], true)
  if (state !== 'ok') waiting = ''
  feel(); drawList()
}
const showSwitch = on => $('#connect').setAttribute('aria-checked', on)
$('#connect').onclick = () => { const on = $('#connect').getAttribute('aria-checked') !== 'true'; showSwitch(on); run('connect', on) }
function showCard([title, comment]) { const t = $('#ticket'); t.classList.toggle('on', !!title); $('strong', t).textContent = title; $('p', t).textContent = $('#miniNote').textContent = comment || '' }
function drawList() {
  const words = $('#search').value.toLowerCase().split(/\s+/).filter(Boolean), hits = presets.filter(n => words.every(w => n.toLowerCase().includes(w)))
  $('#presets').replaceChildren(...(hits.length ? hits.map(name => {
    const li = el('li', { className: name === current ? 'now' : name === waiting ? 'busy' : '' }, el('button', { textContent: name, title: '点一下就换：' + name, onclick: () => load(name) })); if (name.startsWith('★ ')) li.append(el('button', { className: 'del', textContent: '✕', title: '删掉这个音色', ariaLabel: `删掉 ${name.slice(2)}`, onclick: () => remove(name.slice(2), name) })); return li
  }) : [el('li', { className: 'empty', textContent: presets.length ? '没有这个节目，换个词试试。' : '还没有音色，点下面的“导入音色”。' })]))
}
async function remove(name, which) { if (await ask('删掉这个音色？', `“${name}”会从音色库里拿掉。音箱现在的声音不变。`)) run('delete', which) }
async function load(name) { waiting = name; drawList(); if (!await run('load', name, $('#keep').checked)) { waiting = ''; drawList() } showChat() }

// ---- 操作 ----
let toastTimer
function toast(text) { const t = $('#toast'); t.textContent = text; t.classList.add('on'); clearTimeout(toastTimer); toastTimer = setTimeout(() => t.classList.remove('on'), 3200) }
async function run(method, ...args) {
  try { const r = await api(method, ...args); if (r && r.error) { toast(r.error); return null } return r || {} } catch (e) { toast('程序没有回应，重开试试'); console.error(e); return null }
}
function ask(title, text, input = null) {
  const d = $('#dialog'), box = $('input', d); $('h3', d).textContent = title; $('p', d).textContent = text; box.hidden = input === null; box.value = input || ''; d.returnValue = 'no'
  $('[value=no]', d).hidden = input === undefined; d.showModal(); if (input !== null) box.select()
  return new Promise(done => { d.onclose = () => done(d.returnValue === 'yes' ? box.value.trim() || true : null) })
}
$('#dialog input').onkeydown = e => { if (e.key === 'Enter') { e.preventDefault(); $('#dialog').close('yes') } }
$('#save').onclick = async () => {
  const name = await ask('给这个音色起个名字', '会存到这台电脑上，不会改动音箱里的记忆。', (score && !score.tones.length ? score.title : $('#ticket strong').textContent).replace(/^(★ |\d+\. )/, ''))
  if (!name || name === true) return
  const r = await run('save', name, false)
  if (r && r.exists && await ask('已经有这个名字了', `要覆盖“${r.exists}”吗？`)) run('save', name, true)
}
$('#import').onclick = async () => {
  const r = await run('import_files'); if (!r) return
  const bad = Object.entries(r.failed || {}); if (bad.length) ask('有文件没能导入', bad.map(([f, why]) => `${f}\n${why}`).join('\n\n'))
}
$('#undo').onclick = async () => { await run('undo'); showChat() }
$('#restore').onclick = async () => { await run('restore'); showChat() }
$('#search').oninput = drawList
// ---- 跟谱换音色 ----
let score = null
function showScore(s) {
  score = s; const box = $('#score'); box.hidden = !s; if (!s) return
  $('strong', box).textContent = s.title; const store = el('button', { className: 'quiet', textContent: '把现在的声音存给它', title: '下次打开这份谱就用现在的音色', onclick: saveForScore }); $('strong', box).title = s.title
  $('div', box).replaceChildren(...(s.tones.length ? s.tones.map((text, i) => el('button', { className: i === s.now ? 'now' : '', textContent: text, title: '换成它，以后打开这首谱也用它', onclick: async () => { await run('score_tone', i); showChat() } }))
    : [el('p', { textContent: '这首谱没配音色。' }), el('button', { className: 'go', id: 'scoreAI', textContent: thinking ? '正在琢磨…' : '让 AI 配一个', disabled: thinking, title: '按歌名配一个音色，并存给这份谱', onclick: tuneScore })]), store, ...(s.tones[0] === '我存的' ? [el('button', { className: 'quiet', textContent: '删掉我存的', onclick: () => remove(s.title, 0) })] : []))
}
async function saveForScore() {
  const title = score.title, r = await run('score_save', title, false)
  if (r && r.exists && await ask('这份谱已经存过音色', `要换成现在的声音吗？`)) run('score_save', title, true)
}
async function tuneScore() {
  const title = score.title, song = title.replace(/^\d+[-_. ]+/, '').replace(/\(\d+\)|教学版|\bFinal\b/gi, ' ').replace(/\s+/g, ' ').trim() || title
  const file = !$('#practice').hidden && window.playing && window.playing(), part = file && file.tracks[+$('#track').value]
  const wish = [`歌名：${song}`, file && file.artist && `作者：${file.artist}`, part && part.name && `演奏：${part.name}`].filter(Boolean).join('\n')
  await run('ai_new'); if (!await tune(wish, true)) return
  if (score && score.title === title) run('score_save', title, false); else toast('谱已经换了，这个音色没有存')
}
function showFollow(f) {
  $('#followRow').hidden = !f.supported; $('#follow').checked = f.on && !!f.folder; $('#scoresDir').title = f.folder || '还没选'; $('#scoresDir').textContent = f.folder ? '换文件夹' : '选文件夹'
}
$('#follow').onchange = async e => { const on = e.target.checked, r = await run(on && $('#scoresDir').textContent === '选文件夹' ? 'pick_scores' : 'follow', on); if (r) showFollow(r) }
$('#scoresDir').onclick = async () => { const r = await run('pick_scores'); if (r) showFollow(r) }
// ---- 内置 AI ----
let ai = {}
const SERVICE = {
  anthropic: { url: '不填就用 Claude 官方', model: '例如 claude-opus-5-6', models: ['claude-opus-5-6', 'claude-sonnet-5-6', 'claude-haiku-5-5'], hint: '不限 Claude：填上兼容服务的地址，模型名照它的文档填。点地址框可以选。',
    urls: [['https://api.deepseek.com/anthropic', 'DeepSeek'], ['https://dashscope.aliyuncs.com/apps/anthropic', '通义千问'], ['https://api.moonshot.cn/anthropic', 'Kimi'], ['https://open.bigmodel.cn/api/anthropic', '智谱'], ['https://openrouter.ai/api', 'OpenRouter']] },
  openai: { url: '不填就用 OpenAI 官方', model: '按服务商文档填', models: [], hint: 'DeepSeek、通义、Kimi、OpenRouter 等都用这一种，点地址框可以选。本机的 Ollama 不用填密钥。',
    urls: [['https://api.openai.com/v1', 'OpenAI'], ['https://api.deepseek.com', 'DeepSeek'], ['https://dashscope.aliyuncs.com/compatible-mode/v1', '通义千问'], ['https://api.moonshot.cn/v1', 'Kimi'], ['https://open.bigmodel.cn/api/paas/v4', '智谱'], ['https://api.siliconflow.cn/v1', '硅基流动'], ['https://openrouter.ai/api/v1', 'OpenRouter'], ['http://localhost:11434/v1', '本机 Ollama']] },
}
function describeService() {
  const s = SERVICE[$('#aiApi').value], same = $('#aiApi').value === ai.api && $('#aiUrl').value.trim() === ai.base_url
  const other = !!$('#aiUrl').value.trim(), models = other ? [] : s.models // 别家服务的模型名只能照文档填，不推荐 Claude 的
  if (other && s.models.includes($('#aiModel').value)) $('#aiModel').value = ''
  $('#aiUrl').placeholder = s.url; $('#aiModel').placeholder = other ? '照服务商的文档填' : s.model; $('#aiHint').classList.remove('bad'); $('#aiHint').textContent = s.hint + '密钥只存在这台电脑上，每个服务分开存。'
  $('#aiUrls').replaceChildren(...s.urls.map(([value, label]) => el('option', { value, label }))); $('#aiModels').replaceChildren(...models.map(value => el('option', { value })))
  $('#aiKey').placeholder = same && ai.has_key ? '已经存好了，要换才填' : '以前存过就不用再填'; $('#aiForget').hidden = !(same && ai.has_key)
}
function setupAI() {
  const d = $('#aiDialog'); $('#aiKey').value = ''; $('#aiApi').value = ai.api; $('#aiModel').value = ai.model; $('#aiUrl').value = ai.base_url
  describeService(); d.returnValue = 'no'; d.showModal()
  return new Promise(done => {
    d.onclose = async () => {
      if (d.returnValue !== 'yes') { $('#aiKey').value = ''; return done(false) }
      const r = await api('ai_save', $('#aiKey').value, $('#aiModel').value, $('#aiUrl').value, $('#aiApi').value).catch(() => ({ error: '程序没有回应，重开试试' }))
      if (r.error) { d.returnValue = 'no'; d.showModal(); $('#aiHint').textContent = r.error; return $('#aiHint').classList.add('bad') } // 没存上，留着让人改
      $('#aiKey').value = ''; ai = r; toast(ai.ready ? 'AI 设置存好了' : '存好了，不过还没填密钥'); done(ai.ready)
    }
  })
}
$('#aiApi').onchange = () => { const same = $('#aiApi').value === ai.api; $('#aiUrl').value = same ? ai.base_url : ''; $('#aiModel').value = same ? ai.model : ''; describeService() }
$('#aiUrl').oninput = describeService
$('#aiModel').onfocus = () => $('#aiModel').select()
$('#aiSetup').onclick = setupAI
$('#aiForget').onclick = async () => { const r = await run('ai_forget'); if (r) { ai = r; $('#aiDialog').close('no'); toast('密钥删掉了') } }
$('#aiDialog form').onkeydown = e => { if (e.key === 'Enter' && e.target.tagName === 'INPUT') { e.preventDefault(); $('#aiDialog').close('yes') } }
// 正在改的音色：接着说就在它上面改，点“换一首”从头来
async function showChat(title) {
  if (title === undefined) title = await api('ai_chat').catch(() => null)
  if (typeof title !== 'string') title = ''
  $('#songLabel').textContent = title ? '还想怎么改？' : '今天想弹什么？'; $('#songLabel').title = title; $('#aiNew').hidden = !title
  $('#song').placeholder = title ? '接着说，比如“高音加一点”' : '歌名加歌手，或者“再温暖一点，混响大些”'
  if (!$('#aiGo').disabled) $('#aiGo').textContent = title ? '接着调' : '替我调'
}
$('#aiNew').onclick = async () => { await run('ai_new'); await showChat(); $('#song').focus() }
$('#song').onkeydown = e => { if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) { e.preventDefault(); $('#request').requestSubmit() } }
let thinking = false
// 让 AI 按一句话调音，成功时返回 true
async function tune(wish, song = false) {
  if (thinking) return false
  if (mood.state !== 'ok') { toast(mood.state === 'idle' ? '先打开“连接”开关' : '先连上音箱再调'); return false }
  if (!ai.ready && !await setupAI()) return false
  const go = $('#aiGo'), label = text => { go.textContent = text; const b = $('#scoreAI'); if (b) { b.textContent = text; b.disabled = true } }
  thinking = go.disabled = true; document.body.classList.add('thinking'); say(LINES.think, true)
  let n = 0; const timer = setInterval(() => { label(`正在琢磨… ${++n} 秒`); if (n % 8 === 0) say(LINES.think, true) }, 1000); label('正在琢磨…')
  const r = await run('ai', wish, song)
  clearInterval(timer); thinking = go.disabled = false; await showChat(); showScore(score); document.body.classList.remove('thinking')
  if (!r) { say(LINES.stuck, true); return false }
  const missed = r.not_accepted_by_amp || []
  if (missed.length) toast(`有 ${missed.length} 项音箱没接受：${missed.join('、')}`); else if (r.warnings) toast('主音量已按你设的上限压住')
  return true
}
$('#request').onsubmit = async e => {
  e.preventDefault(); const wish = $('#song').value.trim()
  if (!wish) { $('#song').focus(); return toast('先写首歌，或者说说想要什么声音') }
  if (await tune(wish)) $('#song').value = ''
}

const HANDLE = {
  rack: club.render, companion_reply: companion.reply, practice_boundary: companion.boundary,
  status: showStatus, state: showState, card(title, comment) { showCard([title, comment]); current = presets.includes(title) ? title : ''; drawList(); hop(); say(LINES.agent, true) },
  param(unit, param, value) {
    if (unit === 'GuitarProc' && /Enable$/.test(param)) { const p = pedals[param.replace('Enable', '')]; if (p) p.power(!!value) }
    else if (param === 'SpkSimType') setCab(Math.round(value)); else { show(`${unit}.${param}`, value); feel() }
  },
  score(s) { showScore(s); showChat() },
  connect: showSwitch, library(text, names) { presets = names; drawList(); toast(text) }, saved(name, names) { presets = names; drawList(); toast(`存好了：${name}`) },
  loaded(name, skipped) { waiting = ''; current = presets.includes(name) ? name : ''; showCard([name, '']); drawList(); hop(); say(LINES.load, true); if (skipped.length) toast(`有 ${skipped.length} 项音箱没接受：${skipped.join('、')}`) },
  error: text => { waiting = ''; drawList(); toast(text) }, note: toast,
}
async function start() {
  info = await api('boot'); presets = info.presets; ai = info.ai || {}
  club.start(info.rack)
  companion.start(info.companion)
  setupUpdates(info)
  const seg = (id, names, choose) => $(id).append(...Object.entries(names).map(([v, text]) => { const b = el('button', { textContent: text, onclick: () => choose(v) }); b.dataset.v = v; return b }))
  const amp = (category, character) => { const id = Object.keys(info.amps).find(k => info.amps[k] === `${category} / ${character}`); if (id) { setAmp(id); hop(); feel(); run('model', 'Amp', id) } }
  seg('#category', CATEGORY, v => amp(v, mood.character || 'Classic')); seg('#character', CHARACTER, v => amp(mood.category || 'Clean', v))
  $('#ampKnobs').append(...[['Drive', '增益'], ['Master', '主音量'], ['Bass', '低音'], ['Mid', '中音'], ['Treble', '高音']].map(([p, t]) => knob('Amp', p, t)))
  $('#volKnobs').append(knob('global', 'GuitarVolume', '吉他音量'), knob('global', 'AudioVolume', '音乐音量'))
  $('#cabSelect').append(...info.cabs.map((c, i) => el('option', { value: i, textContent: c === 'Bypass' ? '无箱体（直通）' : c }))); $('#cabSelect').onchange = e => { setCab(+e.target.value); queueParam('GuitarProc', 'SpkSimType', +e.target.value) }
  buildPedal('FX1', ['RedComp']); buildPedal('FX2', ['StereoSquareChorus', 'L6Flanger', 'Phaser', 'BiasTremolo']); buildPedal('FX3', ['TapeEcho', 'L6DigitalDelay']); buildPedal('FX4', ['StandardSpring', 'LargePlate1', 'ReallyLargeHall', 'SmallRoom1']); buildPedal('Gate', ['gate'])
  $('#limit').append(...Array.from({ length: 10 }, (_, i) => el('option', { textContent: (i + 1) * 10 }))); $('#limit').value = Math.round(info.limit / 10) * 10; $('#limit').onchange = e => run('set_limit', +e.target.value)
  $('#miniAmp').append(...Object.entries(info.amps).map(([value, name]) => { const [a, b] = name.split(' / '); return el('option', { value, textContent: `${CATEGORY[a]} · ${CHARACTER[b]}` }) })); $('#miniAmp').onchange = e => { setAmp(e.target.value); feel(); run('model', 'Amp', e.target.value) }
  $('.flames').append(...Array.from({ length: 16 }, () => { const i = el('i'); i.style.animationDelay = -Math.random() + 's'; return i }))
  mood.state = ''; drawFace(); showSwitch(info.connect); showStatus(...info.status); if (info.state) showState(...info.state); showCard(info.card); showChat(info.chat); showFollow(info.follow); showScore(info.score); drawList()
  let cursor = info.cursor
  for (;;) {
    try { const [next, events] = await api('poll', cursor); cursor = next; for (const [kind, ...args] of events) if (HANDLE[kind]) HANDLE[kind](...args) } catch (e) { console.error(e); await new Promise(r => setTimeout(r, 1000)) }
  }
}
if (location.protocol === 'thr:' || location.hostname === 'thr.localhost' || location.pathname.startsWith('/dev')) start(); else if (window.pywebview && window.pywebview.api && window.pywebview.api.boot) start(); else addEventListener('pywebviewready', start, { once: true })

function setupUpdates(info) {
  const button = $('#checkUpdate'), dialog = $('#updateDialog'), message = $('p',dialog)
  const install = $('#updateGo'), close = $('#updateClose')
  button.hidden = !info.desktop
  button.textContent = info.version + ' · 检查更新'
  close.onclick = () => dialog.close()
  dialog.oncancel = e => { if (close.disabled) e.preventDefault() }
  button.onclick = async () => {
    install.hidden = true
    dialog.showModal()
    message.textContent = '正在检查 GitHub 正式版…'
    const request = async (action, plan) => {
      close.disabled = true
      try {
        const result = await api(action,plan)
        if (result.error) throw Error(result.error)
        if (result.backup) {
          message.textContent = '已安装。请关闭并重新打开程序，正在运行的 MCP 客户端也请重启。\n旧版保存在 ' + result.backup
        } else if (result.latest) {
          message.textContent = info.version + ' 已是最新正式版。'
        } else {
          const kind = result.delta ? '增量补丁' : '未匹配到增量补丁，将下载完整更新包'
          message.textContent = info.version + ' → ' + result.version + '\n' + kind + ' · ' + (result.size/1048576).toFixed(2) + ' MiB\n安装前会校验文件，保留旧版备份。重开程序后生效。'
          install.hidden = false
          install.onclick = () => {
            install.hidden = true
            message.textContent = '正在下载和校验，请勿退出程序…'
            request('update_install',result)
          }
        }
      } catch (e) { message.textContent = '更新未完成。' + e.message }
      finally { close.disabled = false }
    }
    await request('update_check',null)
  }
}
