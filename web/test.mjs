// Run after "npm run build". Live mode accepts only a disposable local HTTPS server.
import { chromium } from 'playwright-core';
import { strict as assert } from 'node:assert';
import { existsSync } from 'node:fs';
import { mock } from './test-fixture.mjs';

const env = process.env;
const fixture = process.argv.includes('--fixture');
const origin = new URL(fixture ? 'https://127.0.0.1:7444' : env.SHNIR_URL);
assert.equal(origin.protocol, 'https:');
assert(['localhost', '127.0.0.1', '[::1]'].includes(origin.hostname));
const project = fixture ? 'tide' : env.SHNIR_PROJECT_ID;
assert(project, 'SHNIR_PROJECT_ID required');
const executablePath = [
  env.SHNIR_CHROME,
  'C:/Program Files/Google/Chrome/Application/chrome.exe',
  'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe',
  '/usr/bin/google-chrome', '/usr/bin/chromium', '/usr/bin/chromium-browser'
].find(p => p && existsSync(p));
const browser = await chromium.launch({ executablePath });
try {
  for (const role of ['admin','reader']) {
    const token = fixture ? role + '-test-secret' : env['SHNIR_' + role.toUpperCase() + '_TOKEN'];
    assert(token, 'Missing ' + role + ' token');
    const page = await browser.newPage({ ignoreHTTPSErrors: true });
    const errors = [];
    page.setDefaultTimeout(7500);
    page.on('pageerror', e => errors.push(e.message));
    await page.route('**/*', route => {
      if (new URL(route.request().url()).origin !== origin.origin) return route.abort();
      return route.continue();
    });
    if (fixture) await mock(page, origin, role);
    await page.goto(origin.href);
    const input = page.getByLabel('Access token');
    const button = name => page.getByRole('button', { name, exact: true });
    const heading = name => page.getByRole('heading', { name, exact: true });
    const switcher = page.getByRole('combobox', { name: 'Project', exact: true });
    const issue = page.locator('[data-issue]').first();
    const narrow = async () => {
      await page.setViewportSize({ width: 360, height: 800 });
      assert(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth),
        'Page has horizontal overflow');
    };
    await input.waitFor();
    await narrow();
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.waitForSelector('button.primary:has-text("Sign in")');
    await input.fill(token);
    await input.press('Tab');
    await page.waitForSelector('button.primary:enabled');
    await button('Sign in').press('Enter');
    await switcher.waitFor();
    assert(!page.url().includes(token));
    assert(!await page.evaluate(() => Object.keys(localStorage).length || Object.keys(sessionStorage).length));
    assert(!await page.evaluate(() => document.cookie));
    const projects = await switcher.locator('option').evaluateAll(options => options.map(o => o.value));
    if (role === 'reader') assert.deepEqual(projects, [project]);
    else if (projects.length > 1) {
      await switcher.selectOption(projects.find(p => p !== project));
      await heading('Issues').waitFor();
    }
    await switcher.selectOption(project);
    await issue.waitFor();
    if (!fixture && env.SHNIR_EXPECTED_IDS) {
      const expected = JSON.parse(env.SHNIR_EXPECTED_IDS).slice(0,30);
      assert.deepEqual(await page.locator('[data-issue]').evaluateAll(rows => rows.map(row => row.dataset.issue)), expected);
    }
    await button('Permissions').click();
    await page.getByRole('dialog').getByText(role, {exact: true}).first().waitFor();
    await page.keyboard.press('Escape');
    await heading('Permissions').waitFor({ state: 'hidden' });
    if (fixture && role === 'admin') {
      await page.getByRole('searchbox').fill('absent');
      await button('Search').click();
      await heading('No matching issues').waitFor();
      await page.getByRole('link',{name:'Clear filters (1)'}).click();
      await issue.waitFor();
      await page.route('**/issues?*', r => r.abort(), {times:1});
      await button('Refresh').click();
      await page.getByText(/Server unreachable/).waitFor();
      await page.route('**/issues?*', r => r.fulfill({status:403, json:{error:{code:'permission_denied'}}}), {times:1});
      await button('Refresh').click();
      await page.getByText(/do not have permission/).waitFor();
      await button('Refresh').click();
      await page.getByRole('alert').waitFor({state:'hidden'});
      await issue.waitFor();
    }
    const id = await issue.getAttribute('data-issue');
    await page.getByRole('searchbox').fill(id);
    const response = page.waitForResponse(r => new URL(r.url()).searchParams.get('q') === id);
    await button('Search').click();
    const list = await (await response).json();
    assert.equal(list.items[0].issue_id, id);
    await issue.waitFor();
    assert.equal(await issue.getAttribute('data-issue'), id);
    await narrow();
    await issue.click();
    await heading('Stack trace').waitFor();
    assert.equal(await button('Save changes').count(), role === 'admin' ? 1 : 0);
    await narrow();
    if (fixture) {
      await page.getByText('test.cpp:71', {exact: true}).waitFor();
      assert.equal(await page.locator('main img').count(), 0);
      if (role === 'admin') {
        await page.getByLabel('Owner').fill('qa');
        await button('Save changes').click();
        await page.getByText('New', {exact: true}).last().waitFor();
        await page.waitForSelector('button.primary:disabled');
      }
    }
    await page.getByRole('link', {name:'Issues'}).click();
    await issue.waitFor();
    if (role === 'reader') {
      if (!fixture && env.SHNIR_REVOKE_READER === '1') {
        const actor = (await (await page.request.get(origin.origin + '/api/v1/access')).json()).actor_id;
        // Never target a real workspace: only the disposable integration-test identity.
        assert.equal(project, 'tide');
        assert.equal(actor, 'reader');
        const revoke = await page.request.delete(origin.origin + '/api/v1/projects/tide/credentials/reader', {
          headers: { Authorization: 'Bearer ' + env.SHNIR_ADMIN_TOKEN }
        });
        assert.equal(revoke.status(), 200);
      } else {
        await page.route('**/issues?*', r => r.fulfill({status:401, json:{error:{code:'unauthenticated'}}}));
      }
      await button('Refresh').click();
      await input.waitFor();
      assert.equal(await issue.count(), 0);
    } else {
      await button('Sign out').click();
      await input.waitFor();
      await page.reload();
      await input.waitFor();
      assert.equal(await switcher.count(), 0);
    }
    assert.deepEqual(errors, []);
    await page.close();
    console.log('web ' + role + ' ok');
  }
} finally { await browser.close(); }
