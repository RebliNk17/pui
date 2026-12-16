import assert from 'node:assert/strict';
import os from 'node:os';
import path from 'node:path';
import { describe, it } from 'node:test';
import { loadHubConfig } from '../src/config.ts';
import {
  KubernetesSandboxDriver,
  buildDeveloperPod,
  buildDeveloperPvc,
  k8sResourceNames,
  type K8sRequestFn,
} from '../src/drivers/k8s.ts';
import type { DeveloperSandboxSpec } from '../src/drivers/types.ts';

describe('KubernetesSandboxDriver', () => {
  const config = loadHubConfig({
    PUI_HUB_DATA_DIR: path.join(os.tmpdir(), 'pui-hub-k8s-test'),
    PUI_HUB_DRIVER: 'k8s',
    PUI_K8S_NAMESPACE: 'pui-cloud',
    PUI_DAEMON_IMAGE: 'ghcr.io/org/pui-daemon:v1',
    PUI_K8S_PVC_SIZE: '25Gi',
    PUI_K8S_RUNTIME_CLASS: 'gvisor',
  });

  const spec: DeveloperSandboxSpec = {
    developerId: 'dev-uuid-1',
    slug: 'alice-u1234',
    displayName: 'Alice',
    internalToken: 'pod-secret-token-xyz',
  };

  it('builds hardened non-root Pod and PVC manifests per developer', () => {
    const names = k8sResourceNames(spec.slug);
    const pvc = buildDeveloperPvc(config, spec);
    assert.equal((pvc.metadata as Record<string, unknown>).name, names.pvc);

    const pod = buildDeveloperPod(config, spec);
    const podSpec = pod.spec as Record<string, unknown>;
    assert.equal(podSpec.automountServiceAccountToken, false);
    assert.equal(podSpec.runtimeClassName, 'gvisor');
    const secCtx = podSpec.securityContext as Record<string, unknown>;
    assert.equal(secCtx.runAsNonRoot, true);
    assert.equal(secCtx.runAsUser, 1000);

    const containers = podSpec.containers as Record<string, unknown>[];
    assert.equal(containers[0].image, 'ghcr.io/org/pui-daemon:v1');
    const cSec = containers[0].securityContext as Record<string, unknown>;
    assert.equal(cSec.allowPrivilegeEscalation, false);
    assert.deepEqual((cSec.capabilities as Record<string, unknown>).drop, ['ALL']);
  });

  it('creates PVC, Secret, Service, and Pod on wake, and deletes only Pod on scale-to-zero', async () => {
    const resources = new Map<string, Record<string, unknown>>();
    const calls: string[] = [];

    const mockReq: K8sRequestFn = async (method, apiPath, body) => {
      calls.push(`${method} ${apiPath}`);
      const m = apiPath.match(/^\/api\/v1\/namespaces\/[^/]+\/([^/]+)(?:\/([^/]+))?$/);
      if (!m) return { status: 404, body: null, rawText: 'not found' };
      const [, kind, name] = m;

      if (method === 'GET' && name) {
        const key = `${kind}/${name}`;
        const existing = resources.get(key);
        if (!existing) return { status: 404, body: null, rawText: 'not found' };
        return { status: 200, body: existing, rawText: JSON.stringify(existing) };
      }

      if (method === 'POST' && !name && body) {
        const meta = body.metadata as { name: string };
        const stored =
          kind === 'pods'
            ? { ...body, status: { phase: 'Running' } }
            : { ...body };
        resources.set(`${kind}/${meta.name}`, stored);
        return { status: 201, body: stored, rawText: JSON.stringify(stored) };
      }

      if (method === 'DELETE' && name) {
        resources.delete(`${kind}/${name}`);
        return { status: 200, body: { status: 'Success' }, rawText: '{}' };
      }

      return { status: 400, body: null, rawText: 'bad request' };
    };

    const driver = new KubernetesSandboxDriver(config, mockReq);
    const ep = await driver.ensureStarted(spec);
    assert.equal(ep.baseUrl, 'http://pui-dev-alice-u1234.pui-cloud.svc.cluster.local:4817');
    assert.equal(ep.internalToken, spec.internalToken);

    assert.ok(resources.has('persistentvolumeclaims/pui-pvc-alice-u1234'));
    assert.ok(resources.has('secrets/pui-sec-alice-u1234'));
    assert.ok(resources.has('services/pui-dev-alice-u1234'));
    assert.ok(resources.has('pods/pui-dev-alice-u1234'));
    assert.ok(await driver.getRunning(spec));

    // Scale to zero deletes ONLY the pod; PVC, Secret, and Service remain persisted.
    await driver.stop(spec);
    assert.equal(await driver.getRunning(spec), null);
    assert.ok(resources.has('persistentvolumeclaims/pui-pvc-alice-u1234'));
    assert.ok(resources.has('secrets/pui-sec-alice-u1234'));
    assert.ok(resources.has('services/pui-dev-alice-u1234'));

    // Next wake recreates the pod without recreating the PVC.
    const postCallsBefore = calls.filter((c) => c.startsWith('POST ')).length;
    await driver.ensureStarted(spec);
    const newPosts = calls.filter((c) => c.startsWith('POST ')).slice(postCallsBefore);
    assert.deepEqual(newPosts, ['POST /api/v1/namespaces/pui-cloud/pods']);
  });
});
