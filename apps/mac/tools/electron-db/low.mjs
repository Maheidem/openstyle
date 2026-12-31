// The cleanup of the Electron app at low intensity for one text: without a model, and with one.
import { server } from "./source.mjs";

process.env.OPENSTYLE_DB_PATH = ":memory:";
const { getDb, writeSetting } = await server("db.ts");
const { postProcess } = await server("post-process.ts");
writeSetting("llm_cleanup", "true");
writeSetting("cleanup_intensity", "low");
const clean = async () =>
  (await postProcess(process.argv[2], null, { languages: ["en"] })).cleaned;
const without = await clean();
getDb().exec(`
  INSERT INTO own_servers (id, base_url, server_key) VALUES ('s', 'http://127.0.0.1:9', 'k');
  INSERT INTO model_configs (provider, model_id, model_name, type, is_default)
    VALUES ('server', 'server/s/m', 'm', 'llm', 1);
`);
console.log(JSON.stringify([without, await clean()]));
