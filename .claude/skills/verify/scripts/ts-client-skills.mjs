import assert from 'node:assert/strict';
import { dial } from '../../../../clients/ts/dist/src/index.js';

const client = dial(process.argv[2]);
const session = await client.open('memory', { sessionId: 'ts-skills' });
const check = async (enabled) => {
  const { revision, skills } = await session.skills({ allowDegradedFeatures: ['skills.list', 'run.skill_selection'] });
  assert.equal(revision, 'reference-memory-v21');
  assert.equal(skills.session_id, 'ts-skills');
  assert.deepEqual(Object.fromEntries(skills.skills.map((skill) => [skill.name, skill.enabled])), {
    scripted_skill: enabled,
    inactive_skill: false,
  });
};
await check(true);
const { run_id } = await session.submit({
  messages: [{ role: 'user', content: 'Show the scripted catalog.' }],
  delivery: 'auto',
  skill_choice: { disallowed: ['scripted_skill'] },
});
assert.ok(run_id);
await check(false);
await session.cancel(run_id);
await check(true);
console.log('TypeScript skills(): 3 catalogs, scripted skill disabled and restored');
