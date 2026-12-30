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
  millis() { return Math.floor(this.elapsed + (this.playing ? this.now() - this.started : 0)) }
  seconds() { return Math.floor(this.millis()/1000) }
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
  let prefs = {}, clock = new PracticeClock(), session, title = '', finished = false
  let lastActivity = 0, lastTune = 0, tuning = 0, lastRemark = 0, seq = 0, key, recent
  let hide, gesture, greeting, pending, connected = false, ready = false
  let priority = false, probing = false, saving = false
  const linked = () => prefs.kagura
  const night = () => new Date().getHours() >= 22 || new Date().getHours() < 6
  const identifier = () => crypto.getRandomValues(new Uint32Array(4)).join('-')
  const lines = ['拨片在手，随时开练！','我数四下，你来起头？','今天先来一段喜欢的吧。']
  function clear() {
    priority=false
    clearTimeout(hide)
    for (const line of document.querySelectorAll('.girlLine')) line.hidden = true
  }
  function act(name, ms=3200) {
    if (clock.playing) return
    clearTimeout(gesture)
    $('#duo').dataset.act = name
    gesture = setTimeout(() => delete $('#duo').dataset.act,ms)
  }
  function talk(text, action='smile', seconds=6, fromKagura=false) {
    if (clock.playing || (!fromKagura && (!prefs.local || priority || pending))) return
    clear()
    priority=fromKagura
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
    if (clock.playing || !prefs.local || !prefs.touch) return
    clearTimeout(greeting)
    talk(pick(['诶？我的发夹还在吧？','别戳啦，我还在数拍子呢。','要不要一起弹一遍？']), 'wink')
  }
  function tune() {
    if (!ready || clock.playing || !prefs.local) return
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
    else if (state==='busy') talk('今天辛苦啦，下次见！','yay')
    else talk('咦？我去看看琴线。','plug')
  }
  function instrument(previous, current) {
    if (!ready || !current || previous === undefined || current === previous) return
    clearTimeout(greeting)
    talk('换好琴啦，先试试琴桥和琴颈的区别？','wink')
  }
  function sample() {
    if (!session || !title || (!clock.playing && !clock.millis())) return
    const track = $('#track').selectedOptions[0]?.textContent || ''
    const data = {session,key,seq:++seq,title:title.slice(0,80),track:track.slice(0,60),
      playing:clock.playing,played_ms:clock.millis(),speed:Number($('#speed').value)||1,loops:clock.loops,
      last_bar:clock.bar,score_actions:{...clock.actions},guitar:$('#instrument').value.slice(0,40)}
    api('practice_sample',data).catch(()=>{})
  }
  function boundary(status) {
    const s=status.summary
    recent=s?.session
    if (status.session && status.session!==session) clear()
    const duration=ms=>Math.floor(ms/60000)+' 分 '+Math.floor(ms/1000)%60+' 秒'
    $('#sessionInfo').textContent=s?(status.session?'本次':'上次')+'连接 '+duration(s.connected_ms)+' · 跟谱 '+duration(s.played_ms):''
    if (session===status.session) return
    session=status.session
    pending=null
    const playing=clock.playing
    key=identifier()
    clock=new PracticeClock()
    clock.play(playing)
    if (playing) sample()
  }
  async function call() {
    const result=await run('companion_call')
    if (result && linked()) toast(result.link.bridge ? '呼叫已排队，等神乐回话吧。' : '已排队，等神乐连上再送出。')
  }
  function reply(id,text) {
    if (!linked() || id !== recent) return
    pending = {text,at:Date.now()}
    flush()
  }
  function flush() {
    if (!pending || clock.playing || document.hidden || $('dialog[open]')) return false
    const p = pending
    pending = null
    if (!linked() || Date.now()-p.at>120000) return false
    talk(p.text,'wink',12,true)
    return true
  }
  function open(name) {
    clearTimeout(greeting)
    clear()
    delete $('#duo').dataset.act
    key=identifier()
    title=name
    finished=false
    clock=new PracticeClock()
    activity()
  }
  function close() {
    clock.play(false)
    sample()
    open('')
  }
  function play(on) {
    if (clock.playing === on) return
    clock.play(on)
    sample()
    activity()
    if (on) {
      clear()
      finished=false
      delete $('#duo').dataset.act
    } else if (!finished) {
      if (!flush() && prefs.reminders) {
        if (clock.loops >= 3) talk('这一段已经循环了 '+clock.loops+' 次，歇会儿再来？','smile')
        else if (clock.seconds()>=10) talk('我在第 '+(clock.bar||1)+' 小节等你。','look')
      }
    }
  }
  function finish() {
    if (finished) return
    finished=true
    clock.play(false)
    activity()
    if (!flush() && prefs.reminders) talk('收尾！这一遍放完啦，击个掌！','yay',8)
    sample()
  }
  function tick() {
    if (clock.playing) return sample()
    if (document.hidden || $('dialog[open]') || flush() || priority || !prefs.local || !prefs.idle) return
    const idle = performance.now()-lastActivity
    if (idle>=150000 && $('#duo').dataset.act!=='sleep') act('sleep',3600000)
    else if (idle>=45000 && idle<47000) act('look',6000)
  }
  function wakeProgress(link) {
    const d=link.delivery, lines=[]
    if (link.connected && !link.automatic) lines.push('本次连接期间才开启联动，请断开再连接以启用自动通知。')
    if (d?.error) lines.push('无法读取练习通知队列，请检查 THR_HOME 目录权限。')
    const name={start:'练习开始',end:'练习结束',call:'主动呼叫'}
    if (d?.last) {
      const stage={sending:'正在写入 MCP',sent:'已写入 MCP，尚未确认读取',failed:'MCP 写入失败',read:'摘要已读取',replied:'已收到窗口回复'}
      const time=new Date(d.sent).toLocaleTimeString()
      lines.push(time+' · '+name[d.last.reason]+' · '+stage[d.last.stage])
      if (d.last.stage==='sent' && d.age>=30000)
        lines.push('请核对 Kagura 中此服务的 "wake": true 和 [mcp] 日志。')
    }
    if (d?.count) {
      const wait=!link.bridge?'等待桥接连接':d.wait?'冷却还剩 '+d.wait+' 秒':'等待发送'
      lines.push('待发 '+d.count+' 条 · '+name[d.next]+' · '+wait)
    }
    if (!prefs.start && !prefs.end) lines.push('开始和结束通知都已关闭，仅手动呼叫。')
    return lines.join('\n') || '尚无通知。心跳仅表示 MCP 桥接在线。'
  }
  function linkStatus(link) {
    $('#wakeProgress').hidden=!linked()
    $('#wakeProgress').textContent=linked()?wakeProgress(link):
    $('#bridgeHint').classList.toggle('online',link.bridge)
    $('#bridgeHint').textContent=link.bridge?'MCP 桥接已连接':'等待 MCP 连接'
    $('#callKagura').disabled=!linked() || !link.connected || clock.playing
    $('#callHint').textContent=!linked()?'先开启联动。':!link.connected?'连接音箱后可呼叫。':clock.playing?'暂停跟谱后可呼叫。':''
  }
  async function testLink() {
    const button=$('#testKagura'), note=$('#probeResult')
    probing=button.disabled=true
    note.textContent='正在等待新的 MCP 心跳…'
    try {
      const first=await api('companion_link')
      for (let i=0;i<10;i++) {
        await new Promise(resolve=>setTimeout(resolve,750))
        if (!$('#kagura').open) return
        const next=await api('companion_link')
        linkStatus(next)
        if (next.bridge && next.heartbeat!==first.heartbeat) {
          note.textContent='收到新心跳，MCP 桥接正常。未调用模型。'
          return
        }
      }
      note.textContent='没有收到新心跳，请检查 Kagura 的 MCP 启动参数。'
    } catch { note.textContent='无法连接本机调音台。' }
    finally { probing=button.disabled=false }
  }
  function settings(status) {
    const previous=prefs
    prefs=status.prefs
    for (const input of document.querySelectorAll('[data-pref]')) input.checked=prefs[input.dataset.pref]
    $('#localOptions').disabled=!prefs.local
    $('#linkOptions').disabled=!linked()
    $('#openKagura').classList.toggle('linked',linked())
    const duo=$('#duo')
    duo.classList.toggle('night',night() && prefs.local)
    duo.classList.toggle('noIdle',!prefs.local || !prefs.idle)
    duo.classList.toggle('noTouch',!prefs.local || !prefs.touch)
    duo.classList.toggle('noPoses',!prefs.poses)
    if (ready && previous.poses!==prefs.poses) club.resetPose()
    if (!linked()) pending=null
    if ((priority && !linked()) || (!priority && !prefs.local)) clear()
    if (!priority && (!prefs.local || !prefs.idle)) delete duo.dataset.act
    linkStatus(status.link)
  }
  async function refresh() {
    if (saving) return
    const status=await run('companion_status')
    if (status && !saving && status.summary?.session===recent && status.session===session) {
      settings(status)
      boundary(status)
    }
  }
  function start(status) {
    open('')
    settings(status)
    boundary(status)
    ready=true
    $('#openBuddy').onclick=()=>{ $('#buddy').showModal(); refresh() }
    $('#openKagura').onclick=()=>{
      $('#probeResult').textContent=''
      $('#kagura').showModal()
      refresh()
    }
    for (const b of document.querySelectorAll('[data-close]')) b.onclick=()=>b.closest('dialog').close()
    for (const input of document.querySelectorAll('[data-pref]')) input.onchange=async()=>{
      const key=input.dataset.pref
      saving=true
      for (const el of document.querySelectorAll('[data-pref]')) el.disabled=true
      const result=await run('companion_pref',key,input.checked)
      if (result) settings(result)
      else input.checked=prefs[key]
      for (const el of document.querySelectorAll('[data-pref]')) el.disabled=false
      saving=false
    }
    $('#testKagura').onclick=testLink
    $('#callKagura').onclick=()=>{
      if (clock.playing || !session || !linked()) return
      $('#kagura').close()
      call()
    }
    setInterval(()=>{
      if ($('#kagura').open && !probing && !saving) api('companion_link').then(linkStatus).catch(()=>{})
      if ($('#buddy').open && session) refresh()
    },3000)
    for (const event of ['pointerdown','keydown','wheel']) document.addEventListener(event,activity,{passive:true})
    setInterval(tick,1000)
    greeting=setTimeout(()=>{
      if (!document.hidden && !$('dialog[open]') && !title)
        talk(night()?'夜场开张。音量小一点，咱们慢慢来。':pick(lines),'wink')
    },700)
  }
  return {start, boundary, poses:()=>prefs.poses, touch, tune, connection, instrument, open, close, play, finish, reply,
    beat:(beat,pose)=>clock.beat(beat,pose),position:(e,looping)=>clock.position(e,looping)}
})()
