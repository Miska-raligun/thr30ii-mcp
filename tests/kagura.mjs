// Mirror kagura-voice's actual client and listener registration order.
// Seed one pending event per isolated home. No model, audio or hardware.
import { McpClient, StdioTransport } from '@earendil-works/pi-mcp'
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import assert from 'node:assert/strict'

for (const reason of ['start','end']) {
  const home=mkdtempSync(join(tmpdir(),'thr-wake-'))
  const client=new McpClient({name:'kagura',version:'0',requestTimeoutMs:10000})
  const transport=new StdioTransport({
    command:resolve('target/debug/thr30ii'),args:['mcp','--kagura'],
    cwd:process.cwd(),env:{THR_HOME:home},inheritEnv:true,stderr:'pipe',onStderr:c=>console.error(String(c))
  })
  let timer
  try {
    const event={id:'0123456789abcdef0123456789abcdef',reason,at:Date.now(),summary:{session:'demo'}}
    writeFileSync(join(home,'practice.json'),JSON.stringify({pending:[event]}))
    await client.connect(transport)
    await client.listTools({timeoutMs:10000})
    const msg=await new Promise((ok,fail)=>{
      timer=setTimeout(()=>fail(Error('Kagura listener missed '+reason)),12000)
      client.onNotification('notifications/message',ok)
    })
    assert.equal(msg.logger,'kagura.wake')
    assert.equal(typeof msg.data,'string')
    assert.ok(msg.data.includes('id='+event.id))
    assert.ok(!msg.data.includes('NO_REPLY'))
    const r=await client.callTool('get_practice_context',{id:event.id},{timeoutMs:10000})
    assert.equal(JSON.parse(r.content[0].text).reason,reason)
    console.log('Kagura client received and read',reason)
  } finally {
    clearTimeout(timer)
    await client.close()
    rmSync(home,{recursive:true,force:true})
  }
}
