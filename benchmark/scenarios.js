import http from 'k6/http';
import exec from 'k6/execution';
import { SharedArray } from 'k6/data';
import { Counter, Rate, Trend } from 'k6/metrics';

const apiUrl = (__ENV.BASE_URL || 'http://127.0.0.1:8000').replace(/\/+$/, '');
const base = apiUrl.endsWith('/v1') ? apiUrl : apiUrl + '/v1';
const fixture = __ENV.FIXTURE_DIR || './output/fixture';
const workload = __ENV.WORKLOAD || 'mixed';
const phase = __ENV.PHASE || 'measure';
const rate = Number(__ENV.RATE || 100);
const seconds = Number(__ENV.DURATION_SECONDS || 600);
const seed = Number(__ENV.WORKLOAD_SEED || 20261202);
const readOnlyWarm = workload === 'mixed' && phase === 'warm' && __ENV.BENCH_READ_ONLY_WARM === '1';
const diagnostics = __ENV.BENCH_DIAGNOSTICS === '1';
const manifest = workload === 'timeline' ? null : JSON.parse(open(fixture + '/manifest.json'));
const preparedPages = __ENV.PAGES_FILE ? JSON.parse(open(__ENV.PAGES_FILE)) : null;
const tokens = new SharedArray('pre-issued tokens', () => ['login', 'timeline'].includes(workload)
    ? [] : open(fixture + '/tokens.txt').trim().split('\n'));
const followerIds = new SharedArray('publish scenario followers', () => {
    if (!['high', 'low'].includes(workload)) return [];
    return open(fixture + '/' + workload + '-followers.txt').trim().split('\n').map(Number);
});

const mix = [
    ['getTimeline', 32], ['getPost', 21], ['getUser', 8], ['listUserPosts', 5],
    ['listFollowers', 4], ['listFollowing', 4], ['listComments', 5],
    ['followUser', 3], ['unfollowUser', 3], ['likePost', 4], ['unlikePost', 3],
    ['createPost', 3], ['createComment', 3], ['deletePost', 1], ['deleteComment', 1],
];
const contention = ['followUser', 'unfollowUser', 'likePost', 'unlikePost'];
const targets = { getTimeline: 300, getPost: 100, getUser: 100, likePost: 150, unlikePost: 150, login: 500 };
const lists = ['getTimeline', 'listUserPosts', 'listFollowers', 'listFollowing', 'listComments'];
const statuses = {
    followUser: 204, unfollowUser: 204, likePost: 204, unlikePost: 204,
    deletePost: 204, deleteComment: 204, createPost: 201, createComment: 201,
};

let operations;
switch (workload) {
    case 'mixed': operations = mix.map(([op]) => op).filter(op => !readOnlyWarm || !(op in statuses)); break;
    case 'login': operations = ['login']; break;
    case 'timeline': operations = ['getTimeline']; break;
    case 'contention': operations = contention; break;
    case 'high':
    case 'low': operations = ['getTimeline', 'createPost']; break;
    default: throw new Error('WORKLOAD must be mixed, login, timeline, contention, high, or low');
}

const failures = new Rate('unexpected_failure');
const requests = new Counter('measured_requests');
const latency = Object.fromEntries(operations.map(op => [op, new Trend('success_ms_' + op, true)]));
const attempts = Object.fromEntries(operations.map(op => [op, new Counter('attempts_' + op)]));
const samples = Object.fromEntries(operations.map(op => [op, new Counter('samples_' + op)]));
const queries = diagnostics
    ? Object.fromEntries(operations.map(op => [op, new Trend('queries_' + op)])) : {};
const waits = diagnostics
    ? Object.fromEntries(operations.map(op => [op, new Trend('pool_wait_estimate_us_' + op)])) : {};
const deliveries = diagnostics && operations.includes('createPost') ? new Trend('deliveries_per_post') : null;

function arrival(entrypoint, rps) {
    const vuShare = Math.max(1, rps / rate * Number(__ENV.PREALLOCATED_VUS || Math.max(10, Math.ceil(rate / 3))));
    const maxShare = Math.max(vuShare, rps / rate * Number(__ENV.MAX_VUS || Math.max(20, rate)));
    return {
        executor: 'constant-arrival-rate', exec: entrypoint,
        rate: rps, timeUnit: '1s', duration: seconds + 's', gracefulStop: '30s',
        preAllocatedVUs: Math.ceil(vuShare), maxVUs: Math.ceil(maxShare),
    };
}

if (!Number.isInteger(rate) || rate < 1 || !Number.isInteger(seconds) || seconds < 1) {
    throw new Error('RATE and DURATION_SECONDS must be positive integers');
}
const deleteOwners = __ENV.BENCH_READ_ONLY_WARM === '1' ? manifest?.users : manifest?.users / 2;
if (workload === 'mixed' && !readOnlyWarm && Math.floor(rate * seconds / 100) + 1 > deleteOwners) {
    throw new Error('Reduce the mixed deletion sample window or use the reference fixture');
}
const coordinated = workload === 'high' || workload === 'low';
if (coordinated && (rate < 2 || followerIds.length === 0)) {
    throw new Error('A publish-and-read workload requires at least 2 RPS and a follower fixture');
}
const publishRate = Math.max(1, Math.floor(rate / 100));
const thresholds = {
    unexpected_failure: phase === 'measure' ? ['rate<0.001'] : ['rate==0'],
    dropped_iterations: ['count==0'],
    ...(phase === 'measure' ? Object.fromEntries(operations.map(op =>
        ['success_ms_' + op, ['p(99)<' + (targets[op] || 200)]])) : {}),
};
const scenarios = coordinated
    ? { publish: arrival('publish', publishRate), read: arrival('read', rate - publishRate) }
    : { traffic: arrival('traffic', rate) };
// k6 exposes a runtime options object to handleSummary. Keep the configured
// values from initialization so the report can match runs on VU capacity.
const vusByScenario = Object.fromEntries(Object.entries(scenarios).map(([name, config]) =>
    [name, { preallocated: config.preAllocatedVUs, max: config.maxVUs }]));
export const options = {
    scenarios,
    thresholds,
    discardResponseBodies: true,
    summaryTrendStats: ['avg', 'p(50)', 'p(95)', 'p(99)', 'max'],
    systemTags: ['name', 'method', 'status', 'scenario', 'expected_response'],
};

function random(iteration, salt) {
    let value = (iteration ^ seed ^ salt ^ (phase === 'warm' ? 0x326ab77e : 0)) >>> 0;
    value = Math.imul(value ^ (value >>> 16), 0x7feb352d);
    value = Math.imul(value ^ (value >>> 15), 0x846ca68b);
    return (value ^ (value >>> 16)) >>> 0;
}

const schedule = mix.filter(([op]) => operations.includes(op)).flatMap(([op, weight]) => Array(weight).fill(op));
// Each full schedule has the same operation counts.
for (let i = schedule.length - 1; i > 0; i--) {
    const swap = random(i, 0x8a29b) % (i + 1);
    [schedule[i], schedule[swap]] = [schedule[swap], schedule[i]];
}

function firstPost(user) {
    return (user - 1) * manifest.posts_per_user + 1;
}

function listPath(op, target, post) {
    return {
        getTimeline: '/timeline',
        listUserPosts: '/users/' + target + '/posts',
        listFollowers: '/users/' + target + '/followers',
        listFollowing: '/users/' + target + '/following',
        listComments: '/posts/' + post + '/comments',
    }[op];
}

function call(op, method, path, token, body = null, keepBody = false, depth = 0) {
    const headers = body === null ? {} : { 'Content-Type': 'application/json' };
    if (token) headers.Authorization = 'Bearer ' + token;
    const status = statuses[op] || 200;
    const tags = { name: op };
    if (lists.includes(op)) {
        tags.page_depth = String(depth);
        tags.page_size = path.includes('limit=4') ? '4' : '20';
    }
    return http.request(method, base + path, body === null ? null : JSON.stringify(body), {
        headers, tags, redirects: 0, responseType: keepBody ? 'text' : 'none',
        responseCallback: http.expectedStatuses(status),
    });
}

function measured(op, method, path, actor, body = null, token = tokens[actor - 1], depth = 0) {
    const response = call(op, method, path, token, body, false, depth);
    requests.add(1);
    attempts[op].add(1);
    const success = response.status === (statuses[op] || 200);
    failures.add(!success);
    if (success) {
        samples[op].add(1);
        latency[op].add(response.timings.duration);
        if (diagnostics) {
            queries[op].add(Number(response.headers['X-Bench-Queries']));
            waits[op].add(Number(response.headers['X-Bench-Pool-Wait-Us']));
            if (op === 'createPost') deliveries.add(Number(response.headers['X-Bench-Deliveries']));
        }
    }
}

export function setup() {
    if (workload === 'timeline' || workload === 'login') {
        let password = 'rust-social-fixture-password';
        let response = call('login', 'POST', '/auth/login', null, { username: 'user_1', password }, true);
        if (response.status === 401) {
            password = 'ngecap-fixture-password';
            response = call('login', 'POST', '/auth/login', null, { username: 'user_1', password }, true);
        }
        if (response.status !== 200) {
            throw new Error(`Fixture login failed at ${base}/auth/login (HTTP ${response.status}). Check the URL and seed the benchmark fixture on the target.`);
        }
        if (workload === 'login') return { password };
        const token = response.json('access_token');
        if (typeof token !== 'string' || !token) throw new Error('Fixture login response is missing access_token');
        return { token };
    }
    if (workload !== 'mixed') return {};
    if (preparedPages) return preparedPages;
    const pages = {};
    for (const op of lists) {
        pages[op] = [[], []];
        for (let i = 0; i < 16; i++) {
            const actor = i + 2;
            const resource = op === 'listFollowers' ? 1 : actor;
            const path = listPath(op, resource, firstPost(actor) + manifest.posts_per_user - 1);
            let url = path + '?limit=4';
            for (let depth = 0; depth < 2; depth++) {
                const response = call(op, 'GET', url, tokens[actor - 1], null, true);
                if (response.status !== 200) throw new Error('Cursor setup failed for ' + op + ': ' + response.status);
                const cursor = response.json('next_cursor');
                if (!cursor) break;
                url = path + '?limit=4&cursor=' + encodeURIComponent(cursor);
                pages[op][depth].push({ url, actor });
            }
        }
    }
    return pages;
}

export function traffic(pages) {
    if (workload === 'timeline') {
        measured('getTimeline', 'GET', '/timeline', null, null, pages.token);
        return;
    }
    const iteration = exec.scenario.iterationInTest;
    const actor = random(iteration, 0x421) % manifest.users + 1;
    if (workload === 'login') {
        measured('login', 'POST', '/auth/login', null, { username: 'user_' + actor, password: pages.password });
        return;
    }
    const op = workload === 'contention' ? contention[iteration % contention.length] : schedule[iteration % schedule.length];
    const target = workload === 'contention' ? 2 : random(iteration, 0x560) % (manifest.users - 1) + 2;
    const post = workload === 'contention' ? 1 : firstPost(random(iteration, 0x195) % manifest.users + 1);
    if (lists.includes(op)) {
        const percentile = random(iteration, 0x347) % 100;
        const depth = percentile >= 95 ? 2 : percentile >= 80 ? 1 : 0;
        const choices = depth ? pages[op][depth - 1] : [];
        if (choices.length) {
            const choice = choices[random(iteration, 0x6be) % choices.length];
            measured(op, 'GET', choice.url, choice.actor, null, tokens[choice.actor - 1], depth);
        } else {
            measured(op, 'GET', listPath(op, target, post), actor);
        }
        return;
    }
    switch (op) {
        case 'getPost': measured(op, 'GET', '/posts/' + post, actor); break;
        case 'getUser': measured(op, 'GET', '/users/' + target, actor); break;
        case 'followUser':
        case 'unfollowUser': {
            const actorId = workload === 'contention' || actor === target ? 1 : actor;
            measured(op, op === 'followUser' ? 'POST' : 'DELETE', '/users/' + target + '/follow', actorId);
            break;
        }
        case 'likePost':
        case 'unlikePost':
            measured(op, op === 'likePost' ? 'POST' : 'DELETE', '/posts/' + post + '/like',
                workload === 'contention' ? 2 : actor);
            break;
        case 'createPost':
            measured(op, 'POST', '/posts', actor, { body: 'Benchmark post ' + iteration });
            break;
        case 'createComment':
            measured(op, 'POST', '/posts/' + post + '/comments', actor, { body: 'Benchmark comment ' + iteration });
            break;
        case 'deletePost':
        case 'deleteComment': {
            const block = Math.floor(iteration / 100);
            const owner = (phase === 'warm' ? manifest.users - block : block + 1);
            if (op === 'deletePost') {
                const reservedPost = phase === 'measure' ? manifest.delete_post_ids?.[block] : undefined;
                const postId = reservedPost ?? firstPost(owner) + manifest.posts_per_user - 2;
                const author = reservedPost ? Math.floor((postId - 1) / manifest.posts_per_user) + 1 : owner;
                measured(op, 'DELETE', '/posts/' + postId, author);
            } else {
                const comment = (firstPost(owner) - 1) * manifest.comments_stride + 1;
                measured(op, 'DELETE', '/comments/' + comment, owner);
            }
            break;
        }
    }
}

export function publish() {
    const author = Number(manifest[workload + '_author'].id);
    measured('createPost', 'POST', '/posts', author, { body: 'Coordinated benchmark publish ' + exec.scenario.iterationInTest });
}

export function read() {
    const viewer = followerIds[random(exec.scenario.iterationInTest, 0x66d) % followerIds.length];
    measured('getTimeline', 'GET', '/timeline', viewer);
}

export function handleSummary(data) {
    const own = data.metrics;
    const values = name => own[name] ? own[name].values : {};
    const metrics = Object.fromEntries(operations.map(op => [op, {
        attempts: values('attempts_' + op).count || 0,
        samples: values('samples_' + op).count || 0,
        target_ms: targets[op] || 200,
        latency_ms: values('success_ms_' + op),
        ...(diagnostics ? {
            queries: values('queries_' + op),
            pool_wait_estimate_us: values('pool_wait_estimate_us_' + op),
        } : {}),
    }]));
    const completed = values('measured_requests').count || 0;
    const successful = Object.values(metrics).reduce((sum, op) => sum + op.samples, 0);
    const output = {
        workload, phase, seconds, seed, offered_rps: rate, completed,
        achieved_rps: completed / seconds, successful, successful_rps: successful / seconds,
        unexpected_failure_rate: values('unexpected_failure').rate ?? null,
        planned_iterations: rate * seconds, read_only_warm: readOnlyWarm,
        vus_by_scenario: vusByScenario,
        dropped_iterations: values('dropped_iterations').count || 0,
        active_vus: values('vus'), max_vus: values('vus_max'),
        deliveries_per_post: deliveries ? values('deliveries_per_post') : null,
        diagnostics, operations: metrics,
    };
    const filename = __ENV.SUMMARY_FILE || 'stdout';
    return { [filename]: JSON.stringify(output, null, 2) + '\n' };
}
