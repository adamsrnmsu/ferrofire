/** The words the Sync and Test tabs share: one plain title, what a problem means and what to check, for each kind. */
export interface Help { title: string; means: string; check: string }

export const HELP: Record<string, Help> = {
  poll_missing: {
    title: "Points the master did not get",
    means: "The device answered the poll, but some configured points were not in the answer. A DNP3 point with no value from the provider yet counts as offline.",
    check: "Check that the device reaches its provider, and that the point map of the config.xml is the one the device runs.",
  },
  poll_bad: {
    title: "The protocol port serves another value",
    means: "The value a master reads is not the value the device reports on its control port.",
    check: "Run the test again: a value that changes fast can differ between the two reads. If it stays, check the point addresses in the config.xml.",
  },
  poll_error: {
    title: "The poll as a master failed",
    means: "The device did not complete the exchange. A device with room for one master may close a second session.",
    check: "Check whether another master holds the port, and the event log of the device. Then run the test again.",
  },
  missing_on_provider: {
    title: "Tags the provider does not serve",
    means: "The device config names tags that the provider does not serve. On real bennu these tags read 0 with no error, so the fault stays hidden.",
    check: "Check the provider model for these tags, or remove the points from the device config. Then check again in the Sync tab.",
  },
  not_numeric: {
    title: "Tags that give no number",
    means: "The provider serves these tags, but a read gives a value that is not a number.",
    check: "Check the provider model: the tag must give a number. Read the tag with ferrofire probe to see the raw answer.",
  },
  provider_unmapped: {
    title: "Provider tags that no device uses",
    means: "The provider serves these tags, but no field device config maps them. This is only information.",
    check: "Nothing to fix if no device needs them. Add a point to a device config if one does.",
  },
  output_endpoint: {
    title: "Device writes to another provider",
    means: "The output endpoint in the device config is not the provider endpoint that the range names.",
    check: "Set the output endpoint in the device config to the Expected value.",
  },
  input_endpoint: {
    title: "Device listens on another endpoint",
    means: "The input endpoint in the device config is not the one that the range gives to this device.",
    check: "Set the input endpoint in the device config to the Expected value.",
  },
  unreachable: {
    title: "Studio cannot reach the endpoint",
    means: "A connection to this endpoint did not open. The host is down, or the address has no route from Studio.",
    check: "Check that the host runs. Check the address in the range files and the reach map in range.yaml.",
  },
  refused: {
    title: "The endpoint refuses the connection",
    means: "The host answers, but no service listens on this port.",
    check: "Check that the provider or device runs on the host and listens on this port.",
  },
  timeout: {
    title: "The endpoint does not answer in time",
    means: "A connection opened, but no answer came before the time limit.",
    check: "Check the load on the host and the network path. Try the test again.",
  },
  query_error: {
    title: "The provider gives an error to QUERY",
    means: "The provider answered, but not with its list of tags.",
    check: "Check that the address is a ferrofire or bennu provider, and read its log.",
  },
  status_error: {
    title: "The device reports a problem",
    means: "The device answered its STATUS request, but the answer says it is not healthy.",
    check: "Read the device log. Check that its provider runs and that the device config is valid.",
  },
  no_endpoint: {
    title: "The range lists no endpoint for this host",
    means: "The range files give no address that Studio can use for this host.",
    check: "Check the topology and the scenario for this host, and the control entry in range.yaml.",
  },
  yes_no_value: {
    title: "A register cannot give a yes/no input 0 and 1",
    means: "The provider takes only exactly 0 or 1 for this input. The scale of the Modbus register has no count for one of them, so the provider refuses the write. The master sees no error.",
    check: "Write through the point that the text names, or give the register the range 0 to 1 in the config.xml and in the gateway file.",
  },
  outside_register: {
    title: "A value does not fit in the register",
    means: "The provider model reaches a value that is outside the range of the Modbus register. A master reads the end of the range instead.",
    check: "Make the range of the register wider in the config.xml and in the gateway file, or read the point that the text names.",
  },
  gateway_scale: {
    title: "The gateway and the device use another scale",
    means: "The gateway file and the config.xml give different ranges for one register, so every value that goes through it is wrong.",
    check: "Give both files the same minimum and maximum.",
  },
};

export const helpFor = (kind: string): Help => HELP[kind] ?? { title: kind, means: "Studio has no description of this problem.", check: "Read the item text." };

/** `bus-alert.gen_mw` belongs to the element `bus-alert`. A name with no dot is its own element. */
export const elementOf = (tag: string) => tag.split(".")[0]!;

/** Rows grouped by element, in first-seen order. */
export function byElement<T extends { tag: string }>(rows: T[]): [string, T[]][] {
  const m = new Map<string, T[]>();
  for (const r of rows) m.set(elementOf(r.tag), [...(m.get(elementOf(r.tag)) ?? []), r]);
  return [...m];
}

export const plural = (n: number, one: string, many = one + "s") => `${n} ${n === 1 ? one : many}`;
