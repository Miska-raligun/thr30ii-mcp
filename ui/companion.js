'use strict'

// Each opening of a score has one cumulative snapshot. Count wall time only while
// alphaTab is playing. Neither tempo nor seeking changes time already spent.
class PracticeClock {
  constructor(now = () => performance.now()) {
    this.now = now
    this.started = null
    this.elapsed = 0
    this.actions = {}
    this.loops = 0
    this.lastTick = null
    this.bar = 0
  }
  get playing() { return this.started !== null }
  play(on) {
    if (on === this.playing) return
    if (on) this.started = this.now()
    else { this.elapsed += this.now() - this.started; this.started = null }
    this.lastTick = null
  }
  seconds() { return Math.floor((this.elapsed + (this.playing ? this.now() - this.started : 0))/1000) }
  beat(beat, pose) {
    if (!this.playing) return
    this.bar = (beat.voice?.bar?.index ?? -1)+1
    this.actions[pose] = (this.actions[pose] || 0)+1
  }
  position(e, looping) {
    if (!this.playing) return
    if (looping && !e.isSeek && this.lastTick !== null && e.currentTick + 60 < this.lastTick) this.loops++
    this.lastTick = e.currentTick
  }
}

const companion = (() => {
  let mode = 'local', clock = new PracticeClock(), session, title = '', finished = false
  let lastActivity = 0, lastTune = 0, tuning = 0, lastRemark = 0, milestone = 0
  let hide, gesture, pause, greeting, pending, connected = false, ready = false, lastSummary = -1
  const linked = () => mode === 'manual' || mode === 'auto'
  const night = () => new Date().getHours() >= 22 || new Date().getHours() < 6
  const identifier = () => crypto.getRandomValues(new Uint32Array(4)).join('-')
  const lines = ['拨片在手，随时开练！','我数四下，你来起头？','今天先来一段喜欢的吧。']
  function clear() {
    clearTimeout(hide)
    for (const line of document.querySelectorAll('.girlLine')) line.hidden = true
  }
  function act(name, ms=3200) {
    if (clock.playing || mode === 'quiet') return
    clearTimeout(gesture)
    $('#duo').dataset.act = name
    gesture = setTimeout(() => delete $('#duo').dataset.act,ms)
  }
  function talk(text, action='smile', seconds=6) {
    if (mode === 'quiet' || clock.playing) return
    clear()
    act(action)
    const line = !$('#mini').hidden ? $('#miniLine') : $('.stage > #duo') ? $('#stageLine') : $('#sideLine')
    line.textContent = text
    line.hidden = false
    hide = setTimeout(clear,seconds*1000)
    lastRemark = performance.now()
  }
  function activity() {
    lastActivity = performance.now()
    if (['sleep','look'].includes($('#duo').dataset.act)) delete $('#duo').dataset.act
  }
  function touch() {
    activity()
    if (clock.playing || mode === 'quiet') return
    clearTimeout(greeting)
    talk(pick(['诶？我的发夹还在吧？','别戳啦，我还在数拍子呢。','要不要一起弹一遍？']), 'wink')
  }
  function tune() {
    if (!ready || clock.playing || mode === 'quiet') return
    const now = performance.now()
    if (now-lastTune>45000) tuning=0
    if (now-lastTune>500) tuning++
    lastTune=now
    activity()
    if (tuning>=15 && now-lastRemark>30000) {
      tuning=0
      talk('今天是来练琴，还是练拧旋钮呀？','look')
    }
  }
  function connection(state) {
    const was = connected
    connected = state === 'ok'
    if (!ready || was === connected || clock.playing) return
    clearTimeout(greeting)
    if (connected) talk('连上啦！先试个和弦？','yay')
    else talk('咦？我去看看琴线。','plug')
  }
  function instrument(previous, current) {
    if (!ready || !current || previous === undefined || current === previous) return
    clearTimeout(greeting)
    talk('换好琴啦，先试试琴桥和琴颈的区别？','wink')
  }
  function summary(reason) {
    const track = $('#track').selectedOptions[0]?.textContent || ''
    return {session,reason,title:title.slice(0,80),track:track.slice(0,60),
      seconds:clock.seconds(),speed:Number($('#speed').value)||1,loops:clock.loops,
      last_bar:clock.bar,score_actions:{...clock.actions},guitar:$('#instrument').value.slice(0,40),
      source:'score_playback',at:new Date().toISOString()}
  }
  function publish(reason) {
    if (!linked() || (mode !== 'auto' && reason !== 'call')) return
    const data = summary(reason)
    if (reason !== 'call' && (data.seconds < 10 || lastSummary === data.seconds)) return
    lastSummary = data.seconds
    api('companion_event',data).then(result => {
      if (data.session !== session || !linked() || reason !== 'call') return
      if (result.error) return toast(result.error)
      talk(result.bridge ? '已经递了小纸条，等她回话吧。' : '还没连到神乐，检查一下 MCP 配置吧。','look')
    }).catch(()=>toast('练习摘要未送出'))
  }
  function reply(id,text) {
    if (!linked() || id !== session) return
    if (clock.playing || $('dialog[open]') || document.hidden) pending = {text,at:Date.now()}
    else talk(text,'wink',12)
  }
  function flush() {
    if (!pending || clock.playing || document.hidden || $('dialog[open]')) return false
    const p = pending
    pending = null
    if (!linked() || Date.now()-p.at>120000) return false
    talk(p.text,'wink',12)
    return true
  }
  function open(name) {
    clearTimeout(pause)
    clearTimeout(greeting)
    clear()
    delete $('#duo').dataset.act
    session=identifier()
    pending=null
    title=name
    finished=false
    clock=new PracticeClock()
    lastSummary=-1
    milestone=0
    activity()
  }
  function close() {
    clock.play(false)
    if (title && !finished) publish('closed')
    open('')
  }
  function play(on) {
    if (clock.playing === on) return
    clock.play(on)
    activity()
    clearTimeout(pause)
    if (on) {
      clear()
      finished=false
      delete $('#duo').dataset.act
    } else if (!finished) {
      if (!flush()) {
        if (clock.loops >= 3) talk('这一段已经循环了 '+clock.loops+' 次，歇会儿再来？','smile')
        else if (clock.seconds()>=10) talk('我在第 '+(clock.bar||1)+' 小节等你。','look')
      }
      pause=setTimeout(()=>publish('break'),15000)
    }
  }
  function finish() {
    if (finished) return
    finished=true
    clock.play(false)
    clearTimeout(pause)
    activity()
    if (!flush()) talk('收尾！这一遍放完啦，击个掌！','yay',8)
    publish('finished')
  }
  function tick() {
    if (clock.playing) {
      const n = Math.floor(clock.seconds()/900)
      if (n>milestone) { milestone=n; publish('milestone') }
      return
    }
    if (mode==='quiet' || document.hidden || $('dialog[open]') || flush()) return
    const idle = performance.now()-lastActivity
    if (idle>=150000 && $('#duo').dataset.act!=='sleep') act('sleep',3600000)
    else if (idle>=45000 && idle<47000) act('look',6000)
  }
  function settings(status) {
    mode=status.mode
    $('#buddyMode').value=mode
    $('#duo').classList.toggle('night',night() && mode!=='quiet')
    $('#callKagura').hidden=$('#bridgeHint').hidden=!linked()
    $('#bridgeHint').textContent=status.bridge?'MCP 陪练通道已连接。':'等待 Kagura 的 mcp --kagura 连接。'
    $('#shareHint').hidden=!linked()
  }
  function start(status) {
    open('')
    settings(status)
    ready=true
    $('#buddyMode').onchange=async e=>{
      const input=e.target
      input.disabled=true
      const result=await run('companion_mode',input.value)
      input.disabled=false
      if (!result) {input.value=mode;return}
      clearTimeout(greeting)
      clearTimeout(pause)
      clear()
      pending=null
      delete $('#duo').dataset.act
      settings(result)
    }
    $('#guitars').addEventListener('toggle',async()=>{
      if (!$('#guitars').open || !linked()) return
      const status=await run('companion_status')
      if (status && status.mode===mode) settings(status)
    })
    $('#callKagura').onclick=()=>{
      if (clock.playing) return $('#bridgeHint').textContent='先暂停一下，免得打断你。'
      $('#guitars').close()
      publish('call')
    }
    for (const event of ['pointerdown','keydown','wheel']) document.addEventListener(event,activity,{passive:true})
    setInterval(tick,1000)
    greeting=setTimeout(()=>{
      if (!document.hidden && !$('dialog[open]') && !title)
        talk(night()?'夜场开张。音量小一点，咱们慢慢来。':pick(lines),'wink')
    },700)
  }
  return {start, touch, tune, connection, instrument, open, close, play, finish, reply,
    beat:(beat,pose)=>clock.beat(beat,pose),position:(e,looping)=>clock.position(e,looping)}
})()
