// Exercise the unmodified web frontend with a temporary home and a basic position drill.
const { chromium } = require('playwright-core')
const fs = require('node:fs')
const path = require('node:path')
const at = require('../ui/vendor/alphatab.js')
const home = process.env.THR_HOME
if (!home || fs.existsSync(path.join(home,'settings.json'))) throw Error('Use a fresh test home')
const importer = new at.importer.AlphaTexImporter()
importer.initFromString('0.6 1.6 2.6 3.6 | 12.1 11.1 10.1 9.1 | r r r r | (0.6 2.5 2.4) (0.6 2.5 2.4) r r | 0.5 1.5 2.5 3.5 | 9.2 10.2 11.2 12.2 | 0.4 1.4 2.4 3.4 | 9.3 10.3 11.3 12.3', new at.Settings())
const score = importer.readScore()
score.title = '把位练习'
score.tempo = 85
score.tracks[0].name = '电吉他'
fs.writeFileSync(path.join(home,'把位练习.gp'),new at.exporter.Gp7Exporter().export(score,new at.Settings()))
fs.writeFileSync(path.join(home,'settings.json'),JSON.stringify({scores_dir:home}))
async function main() {
  const browser = await chromium.launch({channel:'chrome'})
  const page = await browser.newPage({viewport:{width:1440,height:900},locale:'zh-CN',reducedMotion:'reduce'})
  // Fetch bootstrap assets over independent connections to the simulator.
  // Keep UI calls, score data, audio and workers on Chromium's native transport.
  await page.route(/^http:\/\/127\.0\.0\.1:47840\/dev\/(?:[\w.-]+\.(?:css|js))?$/, async route=>{
    const response=await route.fetch({headers:{connection:'close'},timeout:10000})
    if (!response.ok()) throw Error('Failed to load '+response.url())
    await route.fulfill({response})
  })
  const snap = async name => {
    await page.waitForTimeout(420)
    await page.screenshot({path:'preview/'+name+'.png'})
  }
  page.on('pageerror',e=>console.error(e))
  page.setDefaultTimeout(13000)
  try {
    await page.goto('http://127.0.0.1:47840/dev/',{waitUntil:'domcontentloaded'})
    await page.waitForSelector('#bodyShape[d]')
    await page.click('#openKagura')
    await page.check('[data-pref=kagura]')
    await page.waitForSelector('[data-pref=start]:enabled')
    await snap('kagura')
    await page.click('#kagura [data-close]')
    await page.click('#openRack')
    if (await page.locator('#guitars [data-pref], #guitars #costume').count()) throw Error('Settings still nested')
    await page.selectOption('#instrument','LP')
    await page.waitForSelector('#positions button')
    await page.click('#shutRack')
    await snap('idle')
    await page.locator('#connect').evaluate(b=>b.click())
    await page.waitForSelector('body[data-mood=ok]')
    await snap('stage')
    await page.locator('#category [data-v="Hi Gain"]').evaluate(b=>b.click())
    await page.waitForTimeout(600)
    await page.locator('#ampKnobs b').first().evaluate(b=>b.click())
    await page.fill('#ampKnobs input','93')
    await page.press('#ampKnobs input','Enter')
    await snap('gain')
    await page.click('#rigTag')
    await page.selectOption('#instrument','ST')
    await page.waitForSelector('#positions button:nth-child(5)')
    await page.click('#positions button:nth-child(2)')
    await page.waitForSelector('#positions button:nth-child(2)[aria-pressed=true]')
    await snap('guitar')
    await page.click('#shutRack')
    await page.click('#practiceOpen')
    await snap('shelf')
    await page.click('#shelf button')
    await page.waitForSelector('#play:enabled')
    if (await page.isVisible('#shelf')) throw Error('Shelf must be hidden while reading')
    if ((await page.locator('#sheet').boundingBox()).height < 700) throw Error('Sheet lost its vertical space')
    await snap('score')
    await page.click('#openBuddy')
    await page.waitForSelector('#buddy[open]')
    if (!await page.isChecked('[data-pref=local]')) throw Error('Kagura disabled local interactions')
    await snap('buddy')
    await page.click('#buddy [data-close]')
    const queue=()=>JSON.parse(fs.readFileSync(path.join(home,'practice.json'),'utf8')).pending
    if (queue().length!==1 || queue()[0].reason!=='start') throw Error('Expected one start')
    await page.click('#play')
    for (const pose of ['low','high','rest','chord']) {
      await page.waitForSelector('#duo[data-pose='+pose+']')
      await snap(pose)
    }
    await page.waitForSelector('#miniLine:visible',{timeout:24000})
    await snap('finish')
    if (queue().length!==1) throw Error('Unexpected mid-session wake')
    await page.locator('#connect').evaluate(b=>b.click())
    await page.waitForSelector('body[data-mood=idle]')
    const events=queue(), result=events[1]?.summary, score=result?.scores[0]
    if (events.length!==2 || events[1].reason!=='end' || result.session!==events[0].summary.session ||
        result.played_ms<10000 || result.connected_ms<result.played_ms ||
        !score?.score_actions.high || !score.score_actions.low)
      throw Error('Bad connection summary: '+JSON.stringify(events))
    await require('./club.cjs')(page)
  } catch(e) { console.error(e); await snap('debug').catch(console.error); throw e }
  finally { await browser.close() }
}
main().catch(e=>{ console.error(e); process.exitCode=1 })
