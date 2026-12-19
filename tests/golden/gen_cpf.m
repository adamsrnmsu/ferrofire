% PV and QV goldens for tests/verify_cpf.rs from MATPOWER 8.1 runcpf (legacy core). Run by tools/golden-cpf.sh in the
% ff-octave container: MATPOWER at /mp (read-only), the committed cases at /cases, output to /out. PV: loads and non-reference generation times 2,
% default cpf options (pseudo arc length, fixed step 0.05, stop at the nose, no limits). QV: the load bus held at each
% voltage by an added generator with no Q limit, swept up and down from the base voltage, warm from the previous point.
1;

function s = jn(x)
  s = ['[' strjoin(arrayfun(@(a) sprintf('%.17g', a), x(:)', 'UniformOutput', false), ', ') ']'];
end

function [v, q] = sweep(m, pts, mpopt)
  define_constants;
  v = []; q = [];
  for x = pts
    m.gen(end, VG) = x;
    r = runpf(m, mpopt);
    if ~r.success
      break;
    end
    v(end+1) = x;
    q(end+1) = r.gen(end, QG);
    m.bus(:, [VM VA]) = r.bus(:, [VM VA]);
  end
end

function [v0, v, q] = qv(mb, rb, k, mpopt)
  define_constants;
  m = rmfield(mb, 'gencost');   % ext2int would reorder gencost along the longer gen table
  m.bus(:, [VM VA]) = rb.bus(:, [VM VA]);
  m.bus(k, BUS_TYPE) = PV;
  g = zeros(1, size(m.gen, 2));
  g([GEN_BUS QMAX QMIN MBASE GEN_STATUS]) = [m.bus(k, BUS_I) 9999 -9999 m.baseMVA 1];
  m.gen(end+1, :) = g;
  v0 = rb.bus(k, VM);
  grid = (50:120) / 100;
  grid = grid(abs(grid - v0) > 1e-6);
  [vb, qb] = sweep(m, v0, mpopt);
  [vu, qu] = sweep(m, grid(grid > v0), mpopt);
  [vd, qd] = sweep(m, fliplr(grid(grid < v0)), mpopt);
  v = [fliplr(vd) vb vu];
  q = [fliplr(qd) qb qu];
end

cd('/mp');
install_matpower(1, 0, 0);
define_constants;
mpopt = mpoption('verbose', 0, 'out.all', 0, 'cpf.stop_at', 'NOSE', 'exp.use_legacy_core', 1);
assert(mpopt.exp.use_legacy_core == 1);
cases = {'case9', 'case14'};
qbus = [5, 14];
for c = 1:2
  mb = loadcase(sprintf('/cases/ff_%s.m', cases{c}));
  rb = runpf(mb, mpopt);
  assert(rb.success == 1);
  mt = mb;
  mt.bus(:, [PD QD]) = 2 * mb.bus(:, [PD QD]);
  mt.gen(:, PG) = 2 * mb.gen(:, PG);
  r = runcpf(mb, mt, mpopt);
  [v0, v, q] = qv(mb, rb, qbus(c), mpopt);
  vm = abs(r.cpf.V)';
  rows = cell(1, size(vm, 1));
  for i = 1:size(vm, 1)
    rows{i} = jn(vm(i, :));
  end
  f = fopen(sprintf('/out/cpf_%s.json', cases{c}), 'w');
  fprintf(f, '{"case": "%s", "tool": "MATPOWER %s", "octave": "%s", "image": "%s", "core": "legacy",\n', ...
          cases{c}, getenv('COMMIT'), version(), getenv('IMAGE_FROM'));
  fprintf(f, ' "base_vm": %s, "base_load_mw": %.17g,\n', jn(rb.bus(:, VM)), sum(mb.bus(:, PD)));
  fprintf(f, ' "pv": {"done": "%s", "max_lam": %.17g, "lam": %s,\n  "vm": [%s]},\n', ...
          r.cpf.done_msg, r.cpf.max_lam, jn(r.cpf.lam), strjoin(rows, ',\n   '));
  fprintf(f, ' "qv": {"bus": %d, "v0": %.17g, "v": %s,\n  "q_mvar": %s}}\n', qbus(c), v0, jn(v), jn(q));
  fclose(f);
  printf('%s: max_lam %.15g, %d points, qv %d points\n', cases{c}, r.cpf.max_lam, numel(r.cpf.lam), numel(v));
end
