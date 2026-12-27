// Reach the TV from one of this PC's own addresses: relay.ts <pc address> <tv address>
// The TV takes apps only from the address set in its developer mode. With a
// VPN that also routes the home network, sdb would arrive from another one.
import { connect, createServer } from "node:net";

const [pc, tv] = process.argv.slice(2);
if (!pc || !tv) throw new Error("relay.ts <pc address> <tv address>");

createServer((near) => {
  const far = connect({ host: tv, port: 26101, localAddress: pc });
  near.pipe(far).pipe(near);
  near.on("error", () => far.destroy());
  far.on("error", (e) => {
    console.error(String(e));
    near.destroy();
  });
}).listen(26101, "127.0.0.1", () => console.log(`127.0.0.1:26101 -> ${tv} from ${pc}`));
