import { chromium } from 'playwright-core';
import fs from 'node:fs';
const base='http://127.0.0.1:47820'; const out='../.tmp/round4/shots'; fs.mkdirSync(out,{recursive:true});
const only=process.argv[2]||'all';
const browser=await chromium.launch({executablePath:'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe',headless:true,args:['--no-sandbox','--disable-gpu','--autoplay-policy=no-user-gesture-required']});
const ctx=await browser.newContext({viewport:{width:1480,height:940},deviceScaleFactor:1}); const page=await ctx.newPage();
const logs=[]; page.on('console',m=>{if(m.type()==='error')logs.push(m.text());}); page.on('pageerror',e=>logs.push('PAGEERROR '+e.message));
async function go(path,name,wait=1400){ await page.goto(base+path,{waitUntil:'domcontentloaded'}); await page.waitForTimeout(wait); await page.screenshot({path:`${out}/${name}.png`}); console.log('shot',name); }
if(only==='all'||only==='home') await go('/','d-home-light',1800);
if(only==='all'||only==='now') await go('/now','d-now-light',2200);
if(only==='all'||only==='lib'){ await go('/library?tab=tracks','d-library-tracks',1500); await go('/library?tab=albums','d-library-albums',1200); await go('/library?tab=playlists','d-library-playlists',1200); }
if(only==='all'||only==='settings'){ await go('/settings?tab=appearance','d-settings-appearance',1200); await go('/settings?tab=audio','d-settings-audio',1200); await go('/settings?tab=data','d-settings-data',1400); await go('/settings?tab=diagnostics','d-settings-diag',1200); }
if(only==='all'||only==='radio'){ await go('/radio','d-radio',1800); }
if(only==='all'||only==='sources'){ await go('/sources','d-sources',1600); }
if(only==='all'||only==='search'){ await go('/','d-home-base',800); await page.click('.topbar-search'); await page.waitForTimeout(220); await page.locator('#aero-search-input').pressSequentially('y',{delay:60}); await page.waitForTimeout(160); await page.locator('#aero-search-input').pressSequentially('h',{delay:60}); await page.waitForTimeout(650); await page.screenshot({path:`${out}/d-search-light.png`}); console.log('shot search'); }
console.log('ERRORS',JSON.stringify(logs.slice(0,20)));
await browser.close();
