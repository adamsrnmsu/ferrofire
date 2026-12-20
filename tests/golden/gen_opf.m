% DC OPF and MIPS goldens for tests/verify_mips.rs and tests/verify_opf.rs from MATPOWER 8.1 (legacy core). Run by
% tools/golden-opf.sh in the ff-octave container: MATPOWER at /mp (read-only), the committed cases at /cases, output to /out.
% OPF: rundcopf with MIPS on case9 and case14, case9 with one meshed branch rated below its flow (congested) and case9 with
% an angle limit on one meshed branch. MIPS: the problems of t_mips.m through mips and of t_qps_mips.m through qps_mips,
% plus problems that reach the iteration limit and the step size limit.
1;

function s = jn(x)
  s = ['[' strjoin(arrayfun(@(a) sprintf('%.17g', a), x(:)', 'UniformOutput', false), ', ') ']'];
end

function s = header(name)
  s = sprintf('{"case": "%s", "tool": "MATPOWER %s", "octave": "%s", "image": "%s", "core": "legacy",\n', ...
              name, getenv('COMMIT'), version(), getenv('IMAGE_FROM'));
end

function write_opf(name, r, edit)
  define_constants;
  assert(r.success == 1);
  f = fopen(sprintf('/out/opf_%s.json', name), 'w');
  fprintf(f, '%s', header(name));
  fprintf(f, ' "edit": %s, "success": %d, "iterations": %d, "f": %.17g,\n', edit, r.success, r.raw.output.iterations, r.f);
  fprintf(f, ' "bus": {"va": %s, "lam_p": %s},\n', jn(r.bus(:, VA)), jn(r.bus(:, LAM_P)));
  fprintf(f, ' "gen": {"pg": %s, "mu_pmin": %s, "mu_pmax": %s},\n', jn(r.gen(:, PG)), jn(r.gen(:, MU_PMIN)), jn(r.gen(:, MU_PMAX)));
  fprintf(f, ' "branch": {"pf": %s, "mu_sf": %s, "mu_st": %s,\n  "mu_angmin": %s, "mu_angmax": %s}}\n', jn(r.branch(:, PF)), ...
          jn(r.branch(:, MU_SF)), jn(r.branch(:, MU_ST)), jn(r.branch(:, MU_ANGMIN)), jn(r.branch(:, MU_ANGMAX)));
  fclose(f);
  printf('%s: f %.15g, %d iterations\n', name, r.f, r.raw.output.iterations);
end

% Rows of the branches whose two buses each have two or more branches (case9: all but the generator transformers).
function k = meshed(m)
  define_constants;
  ends = [m.branch(:, F_BUS); m.branch(:, T_BUS)];
  deg = @(b) sum(ends == b);
  k = find(arrayfun(deg, m.branch(:, F_BUS)) >= 2 & arrayfun(deg, m.branch(:, T_BUS)) >= 2);
end

function s = mips_json(name, x, f, eflag, out, lam)
  s = sprintf('  {"name": "%s", "eflag": %d, "iterations": %d', name, eflag, out.iterations);
  if eflag == 1
    v = {};
    for fld = {'mu_l', 'mu_u', 'lower', 'upper', 'eqnonlin', 'ineqnonlin'}
      a = [];
      if isfield(lam, fld{1})
        a = lam.(fld{1});
      end
      v{end+1} = sprintf('"%s": %s', fld{1}, jn(a));
    end
    s = sprintf('%s, "x": %s, "f": %.17g,\n   "lambda": {%s}', s, jn(x), f, strjoin(v, ', '));
  end
  s = [s '}'];
  printf('%s: eflag %d, %d iterations, %s\n', name, eflag, out.iterations, out.message);
end

% The problem functions of t_mips.m, unchanged.
function [f, df, d2f] = f2(x)
  a = 100;
  f = a*(x(2)-x(1)^2)^2+(1-x(1))^2;
  df = [  4*a*(x(1)^3 - x(1)*x(2)) + 2*x(1)-2;
          2*a*(x(2) - x(1)^2)                     ];
  d2f = 4*a*[ 3*x(1)^2 - x(2) + 1/(2*a),  -x(1);
              -x(1)                       1/2       ];
end

function [f, df, d2f] = f3(x)
  H = [5 -2 -1; -2 4 3; -1 3 5];
  c = [2; -35; -47];
  f = 1/2 * x'*H*x + c'*x + 5;
  df = H*x + c;
  d2f = H;
end

function [f, df, d2f] = f4(x)
  H = [   1003.1  4.3     6.3     5.9;
          4.3     2.2     2.1     3.9;
          6.3     2.1     3.5     4.8;
          5.9     3.9     4.8     10  ];
  c = zeros(4,1);
  f = 1/2 * x'*H*x + c'*x;
  df = H*x + c;
  d2f = H;
end

function [f, df, d2f] = f5(x)
  c = -[1; 1];
  f = c'*x;
  df = c;
  d2f = zeros(2,2);
end

function [h, g, dh, dg] = gh5(x)
  h = [ -1 -1; 1 1] * x.^2 + [1; -2];
  dh = 2 * [-x(1) x(1); -x(2) x(2)];
  g = []; dg = [];
end

function Lxx = hess5(x, lam, cost_mult)
  mu = lam.ineqnonlin;
  Lxx = 2*[-1 1]*mu*eye(2);
end

function [f, df, d2f] = f6(x)
  f = -x(1)*x(2) - x(2)*x(3);
  df = -[x(2); x(1)+x(3); x(2)];
  d2f = -[0 1 0; 1 0 1; 0 1 0];
end

function [h, g, dh, dg] = gh6(x)
  h = [ 1 -1 1; 1 1 1] * x.^2 + [-2; -10];
  dh = 2 * [x(1) x(1); -x(2) x(2); x(3) x(3)];
  g = []; dg = [];
end

function Lxx = hess6(x, lam, cost_mult)
  if nargin < 3, cost_mult = 1; end
  mu = lam.ineqnonlin;
  Lxx = cost_mult * [0 -1 0; -1 0 -1; 0 -1 0] + ...
          [2*[1 1]*mu 0 0; 0 2*[-1 1]*mu 0; 0 0 2*[1 1]*mu];
end

function [f, df, d2f] = f7(x)
  f = x(1)*x(4)*sum(x(1:3)) + x(3);
  df = [ x(1)*x(4) + x(4)*sum(x(1:3));
         x(1)*x(4);
         x(1)*x(4) + 1;
         x(1)*sum(x(1:3)) ];
  d2f = sparse([ 2*x(4)        x(4)   x(4)  2*x(1)+x(2)+x(3);
            x(4)               0      0     x(1);
            x(4)               0      0     x(1);
            2*x(1)+x(2)+x(3)  x(1)  x(1)    0
      ]);
end

function [h, g, dh, dg] = gh7(x)
  g = sum(x.^2) - 40;
  h = -prod(x) + 25;
  dg = 2*x;
  dh = -prod(x)./x;
end

function Lxx = hess7(x, lam, sigma)
  if nargin < 3, sigma = 1; end
  lambda = lam.eqnonlin;
  mu     = lam.ineqnonlin;
  [f, df, d2f] = f7(x);
  Lxx = sigma * d2f + lambda*2*speye(4) - ...
     mu*sparse([      0     x(3)*x(4) x(2)*x(4) x(2)*x(3);
                  x(3)*x(4)     0     x(1)*x(4) x(1)*x(3);
                  x(2)*x(4) x(1)*x(4)     0     x(1)*x(2);
                  x(2)*x(3) x(1)*x(3) x(1)*x(2)     0  ]);
end

% Newton on its gradient x^3 - 2x + 2 from 0 goes 0, 1, 0, ...: no stop test is met, so MIPS stops at max_it.
function [f, df, d2f] = fcycle(x)
  f = x^4/4 - x^2 + 2*x;
  df = x^3 - 2*x + 2;
  d2f = 3*x^2 - 2;
end

cd('/mp');
install_matpower(1, 0, 0);
define_constants;
mpopt = mpoption('verbose', 0, 'out.all', 0, 'opf.dc.solver', 'MIPS', 'exp.use_legacy_core', 1);
assert(mpopt.exp.use_legacy_core == 1);

for c = {'case9', 'case14'}
  r = rundcopf(loadcase(sprintf('/cases/ff_%s.m', c{1})), mpopt);
  write_opf(c{1}, r, 'null');
end

m9 = loadcase('/cases/ff_case9.m');
r9 = rundcopf(m9, mpopt);
km = meshed(m9);
[~, j] = max(abs(r9.branch(km, PF)) ./ m9.branch(km, RATE_A));
k = km(j);
for s = [0.8 0.6]
  m = m9;
  m.branch(k, RATE_A) = floor(s * abs(r9.branch(k, PF)));
  r = rundcopf(m, mpopt);
  if r.success && r.branch(k, MU_SF) + r.branch(k, MU_ST) > 1e-4 && max(r.bus(:, LAM_P)) - min(r.bus(:, LAM_P)) > 1
    break;
  end
  assert(s == 0.8);
end
write_opf('case9_congested', r, sprintf('{"branch": %d, "rate_a": %.17g}', k, m.branch(k, RATE_A)));

d = r9.bus(m9.branch(km, F_BUS), VA) - r9.bus(m9.branch(km, T_BUS), VA);
[~, j] = max(abs(d));
k = km(j);
m = m9;
m.branch(k, ANGMAX) = floor(8 * abs(d(j))) / 10;
m.branch(k, ANGMIN) = -m.branch(k, ANGMAX);
r = rundcopf(m, mpopt);
assert(r.success && r.branch(k, MU_ANGMIN) + r.branch(k, MU_ANGMAX) > 1e-4);
write_opf('case9_angle', r, sprintf('{"branch": %d, "angmin": %.17g, "angmax": %.17g}', k, m.branch(k, ANGMIN), m.branch(k, ANGMAX)));

% Review Focus 2: every PMIN = PMAX at the OPF dispatch. What MATPOWER gives is written, not asserted.
m = m9;
m.gen(:, [PMIN PMAX]) = [r9.gen(:, PG) r9.gen(:, PG)];
rf = rundcopf(m, mpopt);
fixed = sprintf('{"success": %d, "iterations": %d, "message": "%s"}', rf.success, rf.raw.output.iterations, rf.raw.output.message);
printf('case9_fixed: success %d, %d iterations, %s\n', rf.success, rf.raw.output.iterations, rf.raw.output.message);

p = {};
[x, f, s, out, lam] = mips(@(x)f2(x), [-1.9; 2]);
p{end+1} = mips_json('banana', x, f, s, out, lam);
[x, f, s, out, lam] = mips(@(x)f3(x), [0; 0; 0]);
p{end+1} = mips_json('quad3', x, f, s, out, lam);
A = [1 1 1 1; 0.17 0.11 0.10 0.18];
[x, f, s, out, lam] = mips(@(x)f4(x), [1; 0; 0; 1], A, [1; 0.10], [1; Inf], zeros(4, 1));
p{end+1} = mips_json('qp4', x, f, s, out, lam);
[x, f, s, out, lam] = mips(@(x)f5(x), [1.1; 0], [], [], [], zeros(2, 1), [], @(x)gh5(x), @(x, lam, cm)hess5(x, lam, cm));
p{end+1} = mips_json('nl2', x, f, s, out, lam);
[x, f, s, out, lam] = mips(@(x)f6(x), [1; 1; 0], [], [], [], [], [], @(x)gh6(x), @(x, lam, cm)hess6(x, lam, cm));
p{end+1} = mips_json('nl3', x, f, s, out, lam);
[x, f, s, out, lam] = mips(@(x)f7(x), [1; 5; 5; 1], [], [], [], ones(4, 1), 5 * ones(4, 1), @(x)gh7(x), @(x, lam, cm)hess7(x, lam, cm));
p{end+1} = mips_json('nl4', x, f, s, out, lam);
opt = struct('comptol', 1e-8);
[x, f, s, out, lam] = qps_mips([], [-5; -4; -6], [1 -1 1; -3 -2 -4; 3 2 0], [-Inf; -42; -Inf], [20; Inf; 30], [0; 0; 0], [], [], opt);
p{end+1} = mips_json('lp3', x, f, s, out, lam);
[x, f, s, out, lam] = qps_mips([1 -1; -1 2], [-2; -6], [1 1; -1 2; 2 1], [], [2; 2; 3], [0; 0], [], [], opt);
p{end+1} = mips_json('qp2', x, f, s, out, lam);
[x, f, s, out, lam] = qps_mips(struct('A', sparse([1 1]), 'c', [1; 1], 'u', -1, 'xmin', [0; 0], 'opt', opt));
p{end+1} = mips_json('infeasible', x, f, s, out, lam);
[x, f, s, out, lam] = qps_mips([], -1, [], [], [], 0, [], [], opt);
p{end+1} = mips_json('unbounded', x, f, s, out, lam);
[x, f, s, out, lam] = mips(@(x)fcycle(x), 0);
p{end+1} = mips_json('cycle', x, f, s, out, lam);
% the first Newton step is exactly max_stepsize (1e10) long, which mips.m takes
[x, f, s, out, lam] = qps_mips(1, -1e10, [], [], [], [], [], 0);
p{end+1} = mips_json('big_step', x, f, s, out, lam);

f = fopen('/out/opf_mips.json', 'w');
fprintf(f, '%s', header('mips'));
fprintf(f, ' "case9_fixed": %s,\n "problems": [\n%s\n ]}\n', fixed, strjoin(p, ',\n'));
fclose(f);
