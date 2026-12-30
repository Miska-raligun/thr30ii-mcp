'use strict'
// alphaTab Beat → 姿态。按实际弦、品决定按弦位置，用音高决定情绪。
function performancePose(beat) {
  const notes = (beat?.notes || []).filter(n => !n.isDead)
  if (!notes.length || beat.isRest) return { pose: 'rest', fret: 0 }
  const fret = Math.max(0, ...notes.map(n => n.fret || 0))
  const pitch = Math.max(...notes.map(n => n.realValue ?? 40 + (6 - (n.string || 6)) * 5 + (n.fret || 0)))
  const some = test => notes.some(test)
  let pose = 'normal'
  if (some(n => n.hasBend)) pose = 'bend'
  else if (some(n => n.isPalmMute)) pose = 'low'
  else if (notes.length >= 3 || beat.brushType > 0) pose = 'chord'
  else if (pitch >= 64) pose = 'high'
  else if (pitch <= 49) pose = 'low'
  else if (beat.duration >= 16) pose = 'fast'
  else if (beat.playbackDuration >= 1440) pose = 'hold'
  return { pose, fret, slide: some(n => n.slideOutType > 0 || n.slideInType > 0), vibrato: some(n => n.vibrato > 0) }
}

const club = (() => {
  const labels = { bridge:'琴桥', neck:'琴颈', middle:'中间', 'bridge+neck':'双开', 'bridge+middle':'桥＋中', 'middle+neck':'中＋颈',
    bridge_volume:'桥音量', neck_volume:'颈音量', bridge_tone:'桥音色', neck_tone:'颈音色', volume:'音量', tone:'音色', tone1:'音色 1', tone2:'音色 2' }
  const label = k => Object.hasOwn(labels,k) ? labels[k] : k
  const shapes = {
    LP:'M112 181Q111 151 87 159C68 169 42 145 30 179S53 238 79 214Q89 204 105 209Q121 209 119 198L108 194Z',
    ST:'M112 181Q111 164 127 158Q129 147 105 155C82 176 54 147 34 172S45 234 73 212Q86 199 104 209Q122 221 126 208L109 195Z',
    Tele:'M112 181Q110 156 85 163L53 157C22 156 20 215 50 217L101 210Q118 206 106 194Z',
    SG:'M112 181Q100 167 123 151Q103 148 88 163C66 177 35 146 29 186S67 219 85 207Q104 224 124 217Q103 207 109 194Z'
  }
  let rack, idle = 'normal', last = 0, playing = false, busy = false
  const opt = (value, text) => el('option', { value, textContent:text })
  function draw(g) {
    $('#bodyShape').setAttribute('d', shapes[g.kind])
    $('#pickguard').style.display = ['ST','Tele'].includes(g.kind) ? '' : 'none'
    $('#duo').style.setProperty('--paint', g.color)
    const pickups = $('#pickupArt')
    pickups.replaceChildren()
    const positions = g.pickups.length === 3 ? ['bridge','middle','neck'] : ['bridge','neck']
    positions.forEach((key,i) => {
      const x = 75 + i * 28 / (positions.length - 1)
      const hum = g.pickups[i] === 'H' && !g.current.split
      const rect = document.createElementNS('http://www.w3.org/2000/svg','rect')
      for (const [k,v] of Object.entries({x:x-(hum?6:3), y:176, rx:2, width:hum?12:6, height:22, fill:g.current.position.split('+').includes(key)?'#ff9752':'#fff8e6'})) rect.setAttribute(k,v)
      pickups.append(rect)
    })
  }
  async function change(method, params) {
    if (busy) { render(rack); return false }
    busy = true
    try {
      const r = await api(method, {...params, revision:rack.revision})
      if (r.error) throw Error(r.error)
      if (r.revision > rack.revision) render(r)
      $('#rigError').textContent = ''
      return true
    } catch (e) {
      render(rack)
      $('#rigError').textContent = e.message
      return false
    } finally { busy = false }
  }
  function render(r) {
    if (!r || (rack && rack.revision > r.revision)) return
    const previous = rack?.active
    rack = r
    const g = r.profiles[r.active], next = r.pending?.settings
    const month = new Date().getMonth()+1
    $('#duo').dataset.outfit = r.outfit === 'auto' ? (month>=6 && month<=8?'sailor':[4,5,9,10].includes(month)?'vest':'blazer') : r.outfit
    $('#costume').value = r.outfit
    $('#instrument').replaceChildren(opt('','未选择'), ...Object.values(r.profiles).map(x=>opt(x.id,x.id+' · '+x.pickups)))
    $('#instrument').value = r.active
    $('#physical').hidden = !g
    draw(g || r.profiles.LP)
    companion.instrument(previous,r.active)
    if (previous !== undefined && previous !== r.active && !matchMedia('(prefers-reduced-motion: reduce)').matches)
      $('.axe').animate([{opacity:0,transform:'translateY(20px)'},{opacity:1}],{duration:280})
    $('#rigTag').textContent = !g ? '选吉他 ▾' : next ? '调整建议 ●' : g.id+' · '+label(g.current.position)+' ▾'
    $('#rigTag').classList.toggle('pending', !!next)
    $('#proposal').hidden = !next
    if (!g) return
    const record = settings => change('set_guitar',{id:g.id,settings})
    $('#positions').replaceChildren(...g.positions.map(position => {
      const b = el('button',{textContent:label(position),onclick:()=>record({position})})
      b.setAttribute('aria-pressed',position === g.current.position)
      return b
    }))
    const pots = $('#pot')
    pots.replaceChildren()
    for (const [k,v] of Object.entries(g.current.knobs)) {
      const out = el('output',{textContent:String(v)})
      const slider = el('input',{type:'range',min:0,max:10,step:0.1,value:v,oninput:e=>out.textContent=e.target.value,
        onchange:e=>record({knobs:{[k]:+e.target.value}})})
      pots.append(el('label',{},label(k),slider,out))
    }
    if ('split' in g.current) pots.append(el('label',{},'切单',el('input',{type:'checkbox',checked:g.current.split,onchange:e=>record({split:e.target.checked})})))
    if (next) {
      const changes = []
      if (next.position !== g.current.position) changes.push(label(next.position)+'档')
      for (const [k,v] of Object.entries(next.knobs)) if (v !== g.current.knobs[k]) changes.push(label(k)+' '+v)
      if (next.split !== g.current.split) changes.push(next.split?'打开切单':'关闭切单')
      $('#proposal p').textContent = changes.join(' · ')
      $('#confirmRig').onclick = () => record(next)
    }
  }
  function start(r) {
    if (!r) return
    const stage = $(".stage"), duo = $("#duo")
    function layout() {
      if (document.body.classList.contains("practicing")) return
      const wide = stage.clientWidth >= 1000
      stage.classList.toggle("wide",wide)
      if (wide && duo.parentElement !== stage) $('.actor').before(duo)
      else if (!wide && duo.parentElement === stage) $('.side').prepend(duo)
    }
    layout()
    new ResizeObserver(layout).observe(stage)
    $('#openRack').onclick = $('#rigTag').onclick = () => $('#guitars').showModal()
    $('#playerArt').onclick = e => {
      if (e.target.closest('.girlHead')) companion.touch()
      else $('#guitars').showModal()
    }
    $('#shutRack').onclick = () => $('#guitars').close()
    $('#instrument').onchange = e => change('select_guitar',{id:e.target.value})
    $('#costume').onchange = e => change('outfit',{value:e.target.value})
    $('#ignoreRig').onclick = () => change('dismiss',{})
    const form = $('#newGuitar')
    form.elements.template.replaceChildren(...['LP','ST','HSS','Tele','SG','HSH'].map(k=>opt(k,k+' · '+r.profiles[k].pickups)))
    form.onsubmit = async e => {
      e.preventDefault()
      const p = Object.fromEntries(new FormData(form))
      p.id = p.id.trim()
      p.split = !!p.split
      if (p.positions.trim()) p.positions = p.positions.split(/[,，]/).map(s=>s.trim())
      else delete p.positions
      if (await change('profile',p)) { form.reset(); form.parentElement.open = false }
    }
    render(r)
  }
  function feel(heat,awake) {
    idle = !awake?'rest':heat>.82?'high':heat>.56?'low':'normal'
    if (!playing) $('#duo').dataset.pose = idle
  }
  function state(on) {
    playing = on
    last = 0
    const node = $('#duo')
    node.dataset.pose = on?'normal':idle
    node.classList.remove('slide','vibrato')
    node.style.setProperty('--fret','0px')
  }
  function beat(b) {
    if (!playing) return
    const node = $('#duo'), p = performancePose(b), now = performance.now()
    companion.beat(b,p.pose)
    if (!companion.poses()) return
    node.classList.toggle('slide',!!p.slide)
    node.classList.toggle('vibrato',!!p.vibrato)
    const shift = Math.max(-43,21-3.3*p.fret)
    node.style.setProperty('--fret',shift+'px')
    if (!last || now-last >= 160 || p.pose === 'rest' || node.dataset.pose === 'rest') {
      last = now
      node.dataset.pose = p.pose
    }
    if (p.pose !== 'rest' && !matchMedia('(prefers-reduced-motion: reduce)').matches) {
      const arm = $('.strum')
      arm.getAnimations().forEach(a=>a.cancel())
      arm.animate([{transform:'rotate(-12deg)'},{transform:'rotate('+(p.pose==='chord'?28:12)+'deg)'},{transform:'rotate(0deg)'}],{duration:p.pose==='fast'?95:145})
    }
  }
  return { start, render, feel, state, beat, resetPose:()=>state(playing) }
})()
