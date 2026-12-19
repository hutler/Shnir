import { readFile } from 'node:fs/promises';

// Browser exercises against built assets while the server is being developed.
// Requests never leave the intercepted origin.
export async function mock(page, origin, role) {
  let logged = false;
  const time = '2026-12-19T10:57:00Z';
  const event = {
    event_id: 'e_89', issue_id: 'i_1', occurred_at: time, environment: 'qa', state: 'complete',
    exception: { type: 'AccessViolation', message: '<img src=x onerror=alert(1)>',
      frames: [{file:'test.cpp', line:71, function:'a'.repeat(280)}] },
    attachments:[{file_id:'log_1',kind:'log',size:128,state:'available'}],
    breadcrumbs:[{category:'menu',action:'Click',at:time}], tags:{level:'Test'}
  };
  const issue = {
    issue_id:'i_1',title:'AccessViolation <img src=x>',severity:'error',kind:'crash',status:'New',
    last_seen:time,first_seen:time,owner:'',revision:1,count:11,
    events:[event], history:[{status:'New',actor_id:'tester',at:time}]
  };
  await page.route(origin.origin + '/**', async route => {
    const req = route.request();
    const path = new URL(req.url()).pathname;
    if (path === '/' || /^\/assets\/[a-zA-Z0-9._-]+\.(js|css)$/.test(path)) {
      const file = path === '/' ? '/index.html' : path;
      const body = await readFile(new URL('./dist' + file, import.meta.url));
      return route.fulfill({body, contentType:file.endsWith('html') ? 'text/html' : file.endsWith('js') ? 'text/javascript':'text/css'});
    }
    const ok = json => route.fulfill({json});
    if (path === '/api/v1/session') {
      logged = req.method() === 'POST' && req.postDataJSON().token === role + '-test-secret';
      return ok({csrf:'csrf'});
    }
    if (!logged) return route.fulfill({status:401, json:{error:{code:'unauthenticated'}}});
    if (path.endsWith('/access')) return ok({actor_id:'tester',role,scopes:['read'],csrf:'csrf'});
    if (path.endsWith('/projects')) return ok({items:(role==='admin'?['other','tide']:['tide']).map(project_id=>({project_id,name:project_id}))});
    if (path.endsWith('/issues')) {
      const q = new URL(req.url()).searchParams.get('q');
      return ok({items:path.includes('/tide/') && (!q || q === issue.issue_id) ? [issue] : []});
    }
    if (path.endsWith('/issues/i_1')) {
      if (req.method() === 'PATCH') {
        if (role !== 'admin' || req.headers()['x-csrf-token'] !== 'csrf' || req.headers()['if-match'] !== '1')
          return route.fulfill({status:403});
        issue.owner = req.postDataJSON().owner;
        issue.revision++;
      }
      return ok(issue);
    }
    if (path.endsWith('/events/e_89')) return ok(event);
    return route.fulfill({status:404});
  });
}
