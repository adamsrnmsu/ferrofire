# [2027.1.1](https://github.com/adamsrnmsu/ferrofire/compare/v2026.12.28...v2027.1.1) - 2027-01-01

### 🚀 Features

- _(studio)_ group blocks into a subsystem and go in and out of it (#257) [_(bb7a6fe)_](https://github.com/adamsrnmsu/ferrofire/commit/bb7a6fe20e7a53a059083b978d5b7100675084d2) ([PR 257](https://github.com/adamsrnmsu/ferrofire/pull/257))

- _(studio)_ explain each block, and act on the tester feedback (#256) [_(3eb5a41)_](https://github.com/adamsrnmsu/ferrofire/commit/3eb5a410b443377218004305a364e3927ffb921b) ([PR 256](https://github.com/adamsrnmsu/ferrofire/pull/256))

- _(studio)_ pick a range in Studio and arm it without typing its name (#254) [_(b2a8ed4)_](https://github.com/adamsrnmsu/ferrofire/commit/b2a8ed4000d3c321ba3b269169e4b2c7af091783) ([PR 254](https://github.com/adamsrnmsu/ferrofire/pull/254))

### 🐛 Bug Fixes

- build ferrofire again without the studio feature (#258) [_(762a467)_](https://github.com/adamsrnmsu/ferrofire/commit/762a46746b2e00309ccac315b340523afbada5cd) ([PR 258](https://github.com/adamsrnmsu/ferrofire/pull/258))

# [2026.12.28](https://github.com/adamsrnmsu/ferrofire/compare/v2026.12.22...v2026.12.28) - 2026-12-28

### 🚀 Features

- _(range)_ trace writes, rewind, freeze and test a running range (#252) [_(91a9839)_](https://github.com/adamsrnmsu/ferrofire/commit/91a9839a1a0af190ba34b668ab3e06a5bf4a3c63) ([PR 252](https://github.com/adamsrnmsu/ferrofire/pull/252))

- _(tc6)_ build exports in OpenPLC Editor and import more of its files (#251) [_(97d2d85)_](https://github.com/adamsrnmsu/ferrofire/commit/97d2d8586e496b8c706ac4d353b261463c56c9db) ([PR 251](https://github.com/adamsrnmsu/ferrofire/pull/251))

- _(model)_ import more OpenPLC files and add an inverter response time (#250) [_(2d9e320)_](https://github.com/adamsrnmsu/ferrofire/commit/2d9e3204aaba08e2d8c34b2283b6af0257e787d9) ([PR 250](https://github.com/adamsrnmsu/ferrofire/pull/250))

- _(ladder)_ let one timer or counter be called in several places (#248) [_(ed30cbb)_](https://github.com/adamsrnmsu/ferrofire/commit/ed30cbbdf12d22661e74da2fd01efaa4c0dd47f4) ([PR 248](https://github.com/adamsrnmsu/ferrofire/pull/248))

- _(ladder)_ take timer and counter calls inside IF and CASE (#247) [_(72f81e0)_](https://github.com/adamsrnmsu/ferrofire/commit/72f81e0bea155152abdebbeb813bca41bbf76d73) ([PR 247](https://github.com/adamsrnmsu/ferrofire/pull/247))

- _(templates)_ add EPANET's Net1 water network with checked results (#240) [_(bb255f7)_](https://github.com/adamsrnmsu/ferrofire/commit/bb255f78e3c17c9964984a69b638b9f1e47c6b72) ([PR 240](https://github.com/adamsrnmsu/ferrofire/pull/240))

- _(ladder)_ take ABS, LIMIT, SEL, MIN and MAX in Structured Text (#239) [_(9ed7675)_](https://github.com/adamsrnmsu/ferrofire/commit/9ed76751acb4bfb369c3de7d99f03f680f5944ca) ([PR 239](https://github.com/adamsrnmsu/ferrofire/pull/239))

- _(templates)_ add the full Banshee microgrid of NREL GHOST (#233) [_(a46f822)_](https://github.com/adamsrnmsu/ferrofire/commit/a46f822fbdc39925c897f1405caa0bda334ff51a) ([PR 233](https://github.com/adamsrnmsu/ferrofire/pull/233))

- _(studio)_ push a config to a device and tunnel to range guests (#225) [_(411ff34)_](https://github.com/adamsrnmsu/ferrofire/commit/411ff349043b823d1b7437b4e0bb0a47467894af) ([PR 225](https://github.com/adamsrnmsu/ferrofire/pull/225))

- _(model)_ add pipe networks, wind wakes, sun position, grid inverter (#223) [_(9445b7c)_](https://github.com/adamsrnmsu/ferrofire/commit/9445b7cc29b9a3a698f8588784592e3d4a00e25a) ([PR 223](https://github.com/adamsrnmsu/ferrofire/pull/223))

- _(ladder)_ add Structured Text, Instruction List, REAL and TIME (#221) [_(ec6de3d)_](https://github.com/adamsrnmsu/ferrofire/commit/ec6de3de44b5e3d947bd1330203fb94f62714f5c) ([PR 221](https://github.com/adamsrnmsu/ferrofire/pull/221))

- _(power)_ act on regulator and capacitor controls in a feeder (#224) [_(8aeb7d5)_](https://github.com/adamsrnmsu/ferrofire/commit/8aeb7d5cca4cf9286b93402a7f5df958b99a22e7) ([PR 224](https://github.com/adamsrnmsu/ferrofire/pull/224))

- _(fd)_ reopen a Modbus line live, drive an SEL AMS, publish faults (#222) [_(4bd7979)_](https://github.com/adamsrnmsu/ferrofire/commit/4bd79798bbc7def053a462f770b350744f3d6459) ([PR 222](https://github.com/adamsrnmsu/ferrofire/pull/222))

- _(power)_ let a feeder solve use 30 iterations so the 8500 passes (#215) [_(f1fda4e)_](https://github.com/adamsrnmsu/ferrofire/commit/f1fda4e255e04ac8fc777e934b9cea7051f08c91) ([PR 215](https://github.com/adamsrnmsu/ferrofire/pull/215))

- _(studio)_ add a feeder block that loads a feeder file (#213) [_(5c9b182)_](https://github.com/adamsrnmsu/ferrofire/commit/5c9b1823011a74bce566fbe500060767fd9b31b8) ([PR 213](https://github.com/adamsrnmsu/ferrofire/pull/213))

- _(model)_ add pump, motor and chlorine dosing blocks (#212) [_(5167baa)_](https://github.com/adamsrnmsu/ferrofire/commit/5167baaf3f95d981ab113e36257779b247bffc95) ([PR 212](https://github.com/adamsrnmsu/ferrofire/pull/212))

- _(model)_ run an island on an inverter and react to low frequency (#211) [_(1973959)_](https://github.com/adamsrnmsu/ferrofire/commit/1973959686988394ab5d3400eca67fb73415e892) ([PR 211](https://github.com/adamsrnmsu/ferrofire/pull/211))

- _(ladder)_ change the logic of a live run or device without a restart (#210) [_(df7767c)_](https://github.com/adamsrnmsu/ferrofire/commit/df7767c472eac5e5aecc6e696e04daf8709910c4) ([PR 210](https://github.com/adamsrnmsu/ferrofire/pull/210))

- _(studio)_ write RTU and FEP configs and poll devices as a master (#209) [_(568699f)_](https://github.com/adamsrnmsu/ferrofire/commit/568699f33bd4f7be8767a9e52bce31e76fe4fde4) ([PR 209](https://github.com/adamsrnmsu/ferrofire/pull/209))

- force any ladder variable and run on past a stalled HELICS RTU (#207) [_(cb6b79b)_](https://github.com/adamsrnmsu/ferrofire/commit/cb6b79b32de7f54f26d2e9f146360e570428c9a2) ([PR 207](https://github.com/adamsrnmsu/ferrofire/pull/207))

- add AC optimal power flow and new belt faults (#205) [_(93530d7)_](https://github.com/adamsrnmsu/ferrofire/commit/93530d7f2905fc24f9a893bd6cd9d629f55dd95d) ([PR 205](https://github.com/adamsrnmsu/ferrofire/pull/205))

- add the Kundur template and solve grids with many phase shifts (#204) [_(c6623e1)_](https://github.com/adamsrnmsu/ferrofire/commit/c6623e118348e8e10333f4fc8746bb487d84548b) ([PR 204](https://github.com/adamsrnmsu/ferrofire/pull/204))

- _(studio)_ return a ladder program as JSON for the field device (#201) [_(8630c8f)_](https://github.com/adamsrnmsu/ferrofire/commit/8630c8f9d830cc61f4db259a959d11d0f807eecd) ([PR 201](https://github.com/adamsrnmsu/ferrofire/pull/201))

- _(studio)_ disable, rename, copy and paste blocks (#197) [_(ca8f423)_](https://github.com/adamsrnmsu/ferrofire/commit/ca8f4234612b80ebcc22a44f89f357cdd6f13992) ([PR 197](https://github.com/adamsrnmsu/ferrofire/pull/197))

- _(studio)_ fit the header and panels on a phone screen (#196) [_(f86e3ba)_](https://github.com/adamsrnmsu/ferrofire/commit/f86e3bac1981d013e116807833731c81a01e2d15) ([PR 196](https://github.com/adamsrnmsu/ferrofire/pull/196))

- _(studio)_ accept mode names in every Studio write (#195) [_(49bf14e)_](https://github.com/adamsrnmsu/ferrofire/commit/49bf14ed99b96b8c8a494d1e28c3daa3b852b4b6) ([PR 195](https://github.com/adamsrnmsu/ferrofire/pull/195))

- _(studio)_ connect a range at start and let agents read its events (#184) [_(568ac02)_](https://github.com/adamsrnmsu/ferrofire/commit/568ac028ad948df0f50b64402811a43a2aea93c0) ([PR 184](https://github.com/adamsrnmsu/ferrofire/pull/184))

### 🐛 Bug Fixes

- _(fd)_ show a repeated command in the write list (#246) [_(8ead230)_](https://github.com/adamsrnmsu/ferrofire/commit/8ead23018b35392c2991cea5ac59f4d10c031820) ([PR 246](https://github.com/adamsrnmsu/ferrofire/pull/246))

- _(fep)_ send a repeated command while the tag still shows the first (#245) [_(7dc9eb9)_](https://github.com/adamsrnmsu/ferrofire/commit/7dc9eb9f50796d754117f57eb72273cd1ceca0fc) ([PR 245](https://github.com/adamsrnmsu/ferrofire/pull/245))

- _(fep)_ keep a written value while a slow device shows the old one (#244) [_(f5695bd)_](https://github.com/adamsrnmsu/ferrofire/commit/f5695bda589232e240cf6f92fd867b8e4e8f5fc5) ([PR 244](https://github.com/adamsrnmsu/ferrofire/pull/244))

- _(studio)_ close range test connections with a reset (#237) [_(47a9c0a)_](https://github.com/adamsrnmsu/ferrofire/commit/47a9c0a2f539ef09fe48de4e936f6634e6de1d35) ([PR 237](https://github.com/adamsrnmsu/ferrofire/pull/237))

- _(publish)_ let a root provider hold a whole cycle in its send buffer (#236) [_(1984efe)_](https://github.com/adamsrnmsu/ferrofire/commit/1984efe116a56d2e4749b4f6f57951ad0fb563dc) ([PR 236](https://github.com/adamsrnmsu/ferrofire/pull/236))

- _(ladder)_ refuse block pin modifiers that the TC6 import dropped (#235) [_(30b5dc4)_](https://github.com/adamsrnmsu/ferrofire/commit/30b5dc4d4f372aab3add4e925a0168aa3788f541) ([PR 235](https://github.com/adamsrnmsu/ferrofire/pull/235))

- _(power)_ restart a dead bus at the angle of its neighbours (#232) [_(c96fb6d)_](https://github.com/adamsrnmsu/ferrofire/commit/c96fb6d9093948d3d88df86af65c41b8ccceec52) ([PR 232](https://github.com/adamsrnmsu/ferrofire/pull/232))

- _(studio)_ keep a lesson step red until the learner makes its writes (#231) [_(8489c51)_](https://github.com/adamsrnmsu/ferrofire/commit/8489c51c14e2c9b68d85c7437c6740707e338777) ([PR 231](https://github.com/adamsrnmsu/ferrofire/pull/231))

- _(ibr)_ keep frequency-watt from raising P when p_lo is above p_hi (#230) [_(ce65ad2)_](https://github.com/adamsrnmsu/ferrofire/commit/ce65ad2129e35180e60a51bf205c2d3d4273a087) ([PR 230](https://github.com/adamsrnmsu/ferrofire/pull/230))

- _(studio)_ count a tunnel as open when minimega logs to stderr (#229) [_(e12afc4)_](https://github.com/adamsrnmsu/ferrofire/commit/e12afc44f668c503e74402bf9abd0e34e7a741f3) ([PR 229](https://github.com/adamsrnmsu/ferrofire/pull/229))

- pass CARGO_BUILD_JOBS to make containers, seed the ACTIVSg200 rounding check (#217) [_(d0a5aea)_](https://github.com/adamsrnmsu/ferrofire/commit/d0a5aeaf5b21617435a27095d079fd9f59f7d953) ([PR 217](https://github.com/adamsrnmsu/ferrofire/pull/217))

- _(model)_ scale the inverter's frequency-watt droop by its rating (#218) [_(d7212d5)_](https://github.com/adamsrnmsu/ferrofire/commit/d7212d50405c95b938eed5a2cf54f305b14c2a99) ([PR 218](https://github.com/adamsrnmsu/ferrofire/pull/218))

- clear a dead grid's voltages and five other small faults (#216) [_(faec26c)_](https://github.com/adamsrnmsu/ferrofire/commit/faec26c569375048c6142f9ca37d7424814be63e) ([PR 216](https://github.com/adamsrnmsu/ferrofire/pull/216))

- keep RTUs current after a kill and force ladder tags by keyboard (#208) [_(3e9aeb6)_](https://github.com/adamsrnmsu/ferrofire/commit/3e9aeb632d2d8007ec8f990a26cbbe4bc11c9bb8) ([PR 208](https://github.com/adamsrnmsu/ferrofire/pull/208))

- _(fep)_ stop sending old values back to the device (#206) [_(8cc601c)_](https://github.com/adamsrnmsu/ferrofire/commit/8cc601cd69c2d7aaa59adcd124fa674f75517387) ([PR 206](https://github.com/adamsrnmsu/ferrofire/pull/206))

- _(studio)_ keep an open dialog when a phone rotates (#202) [_(3f6c8cc)_](https://github.com/adamsrnmsu/ferrofire/commit/3f6c8ccb8152cb65d1b7e9de9852f4f6f082c813) ([PR 202](https://github.com/adamsrnmsu/ferrofire/pull/202))

- _(models)_ include the shunts and line charging in the SOAP model (#199) [_(c38e0d4)_](https://github.com/adamsrnmsu/ferrofire/commit/c38e0d4f67183f074cd738219333b164f778d221) ([PR 199](https://github.com/adamsrnmsu/ferrofire/pull/199))

- _(studio)_ refuse text in a field that takes only a number (#194) [_(2ab461e)_](https://github.com/adamsrnmsu/ferrofire/commit/2ab461ecddf9f98eb999508d17c22fb943fe121b) ([PR 194](https://github.com/adamsrnmsu/ferrofire/pull/194))

- _(publish)_ send the last good value instead of NaN or infinity (#193) [_(0fca245)_](https://github.com/adamsrnmsu/ferrofire/commit/0fca2457da26feb62b9459f0aacf817eccd6bd40) ([PR 193](https://github.com/adamsrnmsu/ferrofire/pull/193))

- _(water)_ let low water run free under a raised spillway gate (#192) [_(db95a34)_](https://github.com/adamsrnmsu/ferrofire/commit/db95a341be51a78e001e588642cb791ca42d308f) ([PR 192](https://github.com/adamsrnmsu/ferrofire/pull/192))

- _(opcua)_ warn of a missing certificate only when one is needed (#190) [_(d489400)_](https://github.com/adamsrnmsu/ferrofire/commit/d48940036b19c4efa871f673cd7ad82b3edd8d6b) ([PR 190](https://github.com/adamsrnmsu/ferrofire/pull/190))

- _(templates)_ include the bus 9 shunt in the IEEE 14-bus template (#189) [_(bd2a92f)_](https://github.com/adamsrnmsu/ferrofire/commit/bd2a92f4998187f31a234ab64b014a041cabae85) ([PR 189](https://github.com/adamsrnmsu/ferrofire/pull/189))

- _(testpeers)_ take the deleted igs ICCP peers from our own image (#187) [_(4aac7a5)_](https://github.com/adamsrnmsu/ferrofire/commit/4aac7a5c52e67f1294080e1147503729236dc849) ([PR 187](https://github.com/adamsrnmsu/ferrofire/pull/187))

### 🚜 Refactor

- remove dead code and share repeated helpers (#249) [_(3aa6316)_](https://github.com/adamsrnmsu/ferrofire/commit/3aa631606043958220630d5278ec3bccfa702113) ([PR 249](https://github.com/adamsrnmsu/ferrofire/pull/249))

### ⚡ Performance

- _(feeder)_ mix the last three iterations of the solve (#228) [_(503653e)_](https://github.com/adamsrnmsu/ferrofire/commit/503653e8c7a76327a0570c066f71a490c7051e33) ([PR 228](https://github.com/adamsrnmsu/ferrofire/pull/228))

### 📚 Documentation

- bring the docs up to date with the code before the release (#253) [_(4ea1d91)_](https://github.com/adamsrnmsu/ferrofire/commit/4ea1d91b13cf6ac0fc1dc990c19745edbc724ce3) ([PR 253](https://github.com/adamsrnmsu/ferrofire/pull/253))

- _(verify)_ record what PNNL-33471 says about the 8500 feeder (#243) [_(93391d7)_](https://github.com/adamsrnmsu/ferrofire/commit/93391d7ebb16c44a0e259124fab20f8ab6298af7) ([PR 243](https://github.com/adamsrnmsu/ferrofire/pull/243))

- _(bench)_ record the IEEE 8500 feeder in a range VM (#234) [_(dd3431f)_](https://github.com/adamsrnmsu/ferrofire/commit/dd3431fe57bd2e5a7e350f63de93d3b01e6220f7) ([PR 234](https://github.com/adamsrnmsu/ferrofire/pull/234))

- _(helics)_ name the HELICS bug that delays or loses a command (#227) [_(f4b16ac)_](https://github.com/adamsrnmsu/ferrofire/commit/f4b16ac080c567f621aba4c14c21e4a4bdb167bb) ([PR 227](https://github.com/adamsrnmsu/ferrofire/pull/227))

- use a real-time physics with HELICS RTUs, explain the 1.44 ms p99 (#226) [_(2b4d859)_](https://github.com/adamsrnmsu/ferrofire/commit/2b4d859bfc9b32d3b31248692794577ca9fe92d3) ([PR 226](https://github.com/adamsrnmsu/ferrofire/pull/226))

- _(bench)_ record the quiet-host 8500 bench and the latest-pace sweep (#214) [_(49aa8aa)_](https://github.com/adamsrnmsu/ferrofire/commit/49aa8aa9675be633602a8185f1318cbd91ec25e6) ([PR 214](https://github.com/adamsrnmsu/ferrofire/pull/214))

- _(contract)_ correct the source references of the IPC contract (#186) [_(c15c319)_](https://github.com/adamsrnmsu/ferrofire/commit/c15c31953708b81fe8c868f97f1eca2146f0b4b9) ([PR 186](https://github.com/adamsrnmsu/ferrofire/pull/186))

### 🧪 Testing

- _(verify)_ check 8500, TR-18 and 9-bus inertia on published data (#241) [_(0a1288d)_](https://github.com/adamsrnmsu/ferrofire/commit/0a1288d6f51785b452ebe13e5d9126537b3ff7af) ([PR 241](https://github.com/adamsrnmsu/ferrofire/pull/241))

- _(top)_ stop the terminal test from missing its marker on macOS (#238) [_(b859233)_](https://github.com/adamsrnmsu/ferrofire/commit/b859233c5f41717cd8abc29a9446b0145489ac45) ([PR 238](https://github.com/adamsrnmsu/ferrofire/pull/238))

- run the test suite on macOS and refuse a Mac binary as bundle base (#220) [_(f1b38af)_](https://github.com/adamsrnmsu/ferrofire/commit/f1b38af4ebb37419738fce6f3580b6b286d3d300) ([PR 220](https://github.com/adamsrnmsu/ferrofire/pull/220))

- _(power)_ check the 13, 34 and 123 feeders against IEEE's solutions (#219) [_(76662a3)_](https://github.com/adamsrnmsu/ferrofire/commit/76662a3d2e391fd6397788f5bd39d010e1f15018) ([PR 219](https://github.com/adamsrnmsu/ferrofire/pull/219))

- build 25 integration test binaries instead of 100 (#203) [_(a2cc7ef)_](https://github.com/adamsrnmsu/ferrofire/commit/a2cc7ef1d0e10ed8ab7f5e65a538d73fa4e7ee84) ([PR 203](https://github.com/adamsrnmsu/ferrofire/pull/203))

- _(ci)_ run the port tests on macOS again (#200) [_(967a1b9)_](https://github.com/adamsrnmsu/ferrofire/commit/967a1b99ead556c6445f7c5bd5887ddcf98f4765) ([PR 200](https://github.com/adamsrnmsu/ferrofire/pull/200))

- _(dnp3)_ keep two shortened tests from failing on a slow runner (#198) [_(80d333c)_](https://github.com/adamsrnmsu/ferrofire/commit/80d333c0245212ffb5da98f19ae6d04466c525fe) ([PR 198](https://github.com/adamsrnmsu/ferrofire/pull/198))

- _(fd)_ shorten the real waits in three slow protocol tests (#191) [_(9d3bca1)_](https://github.com/adamsrnmsu/ferrofire/commit/9d3bca1120375e3dea444fb12f2ea21483252e69) ([PR 191](https://github.com/adamsrnmsu/ferrofire/pull/191))

### 🧹 Chore

- _(bench)_ refresh the fdchan lock file and build with --locked (#242) [_(f213603)_](https://github.com/adamsrnmsu/ferrofire/commit/f21360364d6ddf6aa340097967c10307cc5dcf28) ([PR 242](https://github.com/adamsrnmsu/ferrofire/pull/242))

### ⏩ CI/CD

- run the macOS tests three at a time with cargo-nextest (#185) [_(856f5d6)_](https://github.com/adamsrnmsu/ferrofire/commit/856f5d676a0c43bcd731f74dab65f166d433aaa0) ([PR 185](https://github.com/adamsrnmsu/ferrofire/pull/185))

# [2026.12.22](https://github.com/adamsrnmsu/ferrofire/compare/v2026.12.20...v2026.12.22) - 2026-12-22

### 🚀 Features

- _(studio)_ undo and redo for every diagram (#178) [_(505f8b9)_](https://github.com/adamsrnmsu/ferrofire/commit/505f8b96b479861f74b350215c3eeabc41af76a9) ([PR 178](https://github.com/adamsrnmsu/ferrofire/pull/178))

- _(studio)_ keep plots after Stop, close dialogs on Escape, tidy views (#172) [_(1e760e5)_](https://github.com/adamsrnmsu/ferrofire/commit/1e760e5a0d2ae87dabc18171e3d2466ca6a79870) ([PR 172](https://github.com/adamsrnmsu/ferrofire/pull/172))

### 🐛 Bug Fixes

- _(studio)_ keep every header button on screen in a narrow window (#182) [_(65e5c49)_](https://github.com/adamsrnmsu/ferrofire/commit/65e5c49262844abe3ee784fae6e6b626172aa5b5) ([PR 182](https://github.com/adamsrnmsu/ferrofire/pull/182))

- _(power)_ suggest only fixes that can work, explain missing results (#181) [_(d9c314a)_](https://github.com/adamsrnmsu/ferrofire/commit/d9c314a80e5f4dec5853397e228f625da4d591d2) ([PR 181](https://github.com/adamsrnmsu/ferrofire/pull/181))

- _(ladder)_ keep a place that is picked while an edit is saved (#179) [_(4395d9b)_](https://github.com/adamsrnmsu/ferrofire/commit/4395d9bcd6cbab4721eac0c2b3da317a73c210d6) ([PR 179](https://github.com/adamsrnmsu/ferrofire/pull/179))

- _(datagram)_ accept sequence numbers near the 64-bit limit (#176) [_(2eb479d)_](https://github.com/adamsrnmsu/ferrofire/commit/2eb479d2b1ae9aaf5671f7c7e4937679a4564f90) ([PR 176](https://github.com/adamsrnmsu/ferrofire/pull/176))

- _(studio)_ list every tag a write moves, also with a dead device (#180) [_(75d2f7a)_](https://github.com/adamsrnmsu/ferrofire/commit/75d2f7aff837bbd1a1640a09456cde601c6a58fc) ([PR 180](https://github.com/adamsrnmsu/ferrofire/pull/180))

- _(log)_ keep a new process's control socket, stop random CI failures (#175) [_(04ebbdf)_](https://github.com/adamsrnmsu/ferrofire/commit/04ebbdff9f2bd27e174a4822ff406289c51b4590) ([PR 175](https://github.com/adamsrnmsu/ferrofire/pull/175))

- _(power)_ refuse NaN and infinite values in a case file (#173) [_(2339a8d)_](https://github.com/adamsrnmsu/ferrofire/commit/2339a8d373749cfcdafb92f1b7a115d728fa6df8) ([PR 173](https://github.com/adamsrnmsu/ferrofire/pull/173))

- _(fd)_ wait for a serial port that is missing when a server starts (#171) [_(376f761)_](https://github.com/adamsrnmsu/ferrofire/commit/376f761d352c49721f7a15d303ba2fcd0fe778ea) ([PR 171](https://github.com/adamsrnmsu/ferrofire/pull/171))

- _(opc)_ send a keep-alive while a held value waits (#170) [_(234115d)_](https://github.com/adamsrnmsu/ferrofire/commit/234115d0dfe8d64ae6b2e3837c2f33e2d62b96df) ([PR 170](https://github.com/adamsrnmsu/ferrofire/pull/170))

- _(studio)_ stop the Scenarios tab from overwriting or losing scenarios (#169) [_(b3579fe)_](https://github.com/adamsrnmsu/ferrofire/commit/b3579febc613914748d1ebf702a04a5dc551c2df) ([PR 169](https://github.com/adamsrnmsu/ferrofire/pull/169))

### 🚜 Refactor

- _(web)_ one run helper and one error formatter (#168) [_(2c7a5a6)_](https://github.com/adamsrnmsu/ferrofire/commit/2c7a5a64f71433eb696b3119c1b9c7de90e06a67) ([PR 168](https://github.com/adamsrnmsu/ferrofire/pull/168))

- remove duplicate helpers (#152) [_(226cf83)_](https://github.com/adamsrnmsu/ferrofire/commit/226cf83925c2025d35daeed90d82892f30dea931) ([PR 152](https://github.com/adamsrnmsu/ferrofire/pull/152))

### ⚡ Performance

- _(bennu)_ cut analog publish time 5 to 24% with ryu (#166) [_(d93b417)_](https://github.com/adamsrnmsu/ferrofire/commit/d93b4179c816ce6759eb3de09d961c368a8e5803) ([PR 166](https://github.com/adamsrnmsu/ferrofire/pull/166))

- _(expr)_ skip outputs with unchanged inputs, up to 83% faster (#165) [_(5732a60)_](https://github.com/adamsrnmsu/ferrofire/commit/5732a6047ad4b959b50060ebadd772e3c82d791b) ([PR 165](https://github.com/adamsrnmsu/ferrofire/pull/165))

- _(power)_ run power flow 80-88 % faster with a sparse Jacobian (#164) [_(2c34d1c)_](https://github.com/adamsrnmsu/ferrofire/commit/2c34d1c10d620f523d000ae29e90feb2c4a43c3d) ([PR 164](https://github.com/adamsrnmsu/ferrofire/pull/164))

- _(bennu)_ cut the publish tick up to 21% on the 8500-tag model (#163) [_(f0a90c4)_](https://github.com/adamsrnmsu/ferrofire/commit/f0a90c49b839c80e05a93c50db13a4015510a7dd) ([PR 163](https://github.com/adamsrnmsu/ferrofire/pull/163))

- _(top)_ skip the tag table until a viewer attaches (#162) [_(afb956a)_](https://github.com/adamsrnmsu/ferrofire/commit/afb956a2d00bcbd23a38c4b9f3000ec5d3d8511f) ([PR 162](https://github.com/adamsrnmsu/ferrofire/pull/162))

- _(fd)_ cut device receive CPU by 61% with one clock read per datagram (#161) [_(385da39)_](https://github.com/adamsrnmsu/ferrofire/commit/385da39d3811a483af98a5f99d39dfa11383f088) ([PR 161](https://github.com/adamsrnmsu/ferrofire/pull/161))

- _(expr)_ cut ring200sf time 50% by finding island sums once a pass (#160) [_(023eede)_](https://github.com/adamsrnmsu/ferrofire/commit/023eede72bc4b468961f5e70017512a62f577068) ([PR 160](https://github.com/adamsrnmsu/ferrofire/pull/160))

- _(ci)_ cut coverage build CPU time by 40 % with opt-level 1 (#159) [_(d51654e)_](https://github.com/adamsrnmsu/ferrofire/commit/d51654e7380a9ae441f3b5810307475e2cba4193) ([PR 159](https://github.com/adamsrnmsu/ferrofire/pull/159))

- _(power)_ keep the minimum degree order for a repeated pattern (#158) [_(692d401)_](https://github.com/adamsrnmsu/ferrofire/commit/692d40146cf1a7223b46ee2b2d2e9e854d850286) ([PR 158](https://github.com/adamsrnmsu/ferrofire/pull/158))

- add the runtime bench suite (make perf) (#157) [_(f5c7e50)_](https://github.com/adamsrnmsu/ferrofire/commit/f5c7e50a3f77174a34f021b1485d2d010612381b) ([PR 157](https://github.com/adamsrnmsu/ferrofire/pull/157))

- _(build)_ rust-lld, line tables and no job cap for local docker builds (#156) [_(ae590f4)_](https://github.com/adamsrnmsu/ferrofire/commit/ae590f44fdd0ca2a9076854dc3e2d6e1301d2b30) ([PR 156](https://github.com/adamsrnmsu/ferrofire/pull/156))

- _(test)_ cut make test from 266 s to 78 s with cargo-nextest (#154) [_(e88b407)_](https://github.com/adamsrnmsu/ferrofire/commit/e88b407c611048febe3e6a78a03f667a97aa454c) ([PR 154](https://github.com/adamsrnmsu/ferrofire/pull/154))

### 📚 Documentation

- _(perf)_ keep the release profile, no flag set gains over 0.7 % (#167) [_(bee1d1b)_](https://github.com/adamsrnmsu/ferrofire/commit/bee1d1b6303caea7a2d26cf5b326bc7e2b5b9b25) ([PR 167](https://github.com/adamsrnmsu/ferrofire/pull/167))

### 🧪 Testing

- stop random failures in the top and run budget tests (#183) [_(f146884)_](https://github.com/adamsrnmsu/ferrofire/commit/f146884c00fe0ce6898606081a8894b7ba593299) ([PR 183](https://github.com/adamsrnmsu/ferrofire/pull/183))

- cover the inverter blocks, sparse LU and the patched OPC UA crate (#177) [_(e468b4f)_](https://github.com/adamsrnmsu/ferrofire/commit/e468b4f77da800938c28df634564840c250715c5) ([PR 177](https://github.com/adamsrnmsu/ferrofire/pull/177))

- fewer test binaries and table-driven refusal tests (#153) [_(ab28879)_](https://github.com/adamsrnmsu/ferrofire/commit/ab28879d1e665b87be6592debe5377d2da84be11) ([PR 153](https://github.com/adamsrnmsu/ferrofire/pull/153))

### ⏩ CI/CD

- _(release)_ stop arm64 builds from failing on a broken toolchain (#174) [_(77473a9)_](https://github.com/adamsrnmsu/ferrofire/commit/77473a9c4d129a9f4cc7683e3fe5c2731965a53c) ([PR 174](https://github.com/adamsrnmsu/ferrofire/pull/174))

# [2026.12.20](https://github.com/adamsrnmsu/ferrofire/compare/v2026.12.19...v2026.12.20) - 2026-12-20

### 🚀 Features

- _(studio)_ DC optimal power flow in the Power tab (#149) [_(2ef5118)_](https://github.com/adamsrnmsu/ferrofire/commit/2ef5118eb05995eea7f08a9c4416d2e4608f4c6e) ([PR 149](https://github.com/adamsrnmsu/ferrofire/pull/149))

### 🚜 Refactor

- cut the top level from 37 to 27 entries (#151) [_(4aa22d8)_](https://github.com/adamsrnmsu/ferrofire/commit/4aa22d8e39683c01b1fbc92ef68f55635b97d74e) ([PR 151](https://github.com/adamsrnmsu/ferrofire/pull/151))

- remove dead code (#148) [_(906584f)_](https://github.com/adamsrnmsu/ferrofire/commit/906584f09b6cadff201aa032122c3d46daf887b3) ([PR 148](https://github.com/adamsrnmsu/ferrofire/pull/148))

# [2026.12.19](https://github.com/adamsrnmsu/ferrofire/compare/v2026.12.18...v2026.12.19) - 2026-12-19

### 🚀 Features

- _(studio)_ PV and QV voltage stability curves in the Power tab (#147) [_(6e8371a)_](https://github.com/adamsrnmsu/ferrofire/commit/6e8371a235d1ca10ea01b16473df7c92807bce27) ([PR 147](https://github.com/adamsrnmsu/ferrofire/pull/147))

- _(studio)_ IEC 60909 short circuit in the Power tab (#145) [_(f51b6cd)_](https://github.com/adamsrnmsu/ferrofire/commit/f51b6cde8b94379b45ba61e02344e8f40cee551c) ([PR 145](https://github.com/adamsrnmsu/ferrofire/pull/145))

# [2026.12.18](https://github.com/adamsrnmsu/ferrofire/compare/v2026.12.2...v2026.12.18) - 2026-12-18

### 🚀 Features

- _(studio)_ rank power fixes by PTDF, add a DC N-1 screen (#144) [_(a470dad)_](https://github.com/adamsrnmsu/ferrofire/commit/a470dada8ae2efdb0fec849fb8aa11a53516de61) ([PR 144](https://github.com/adamsrnmsu/ferrofire/pull/144))

- _(studio)_ suggest fixes for power violations, solved on a copy (#142) [_(183c937)_](https://github.com/adamsrnmsu/ferrofire/commit/183c9371c6e0143984b29725f3d28073be91989b) ([PR 142](https://github.com/adamsrnmsu/ferrofire/pull/142))

- _(studio)_ analyze scenarios: power edits on a copy, cyber as preview (#141) [_(104a35c)_](https://github.com/adamsrnmsu/ferrofire/commit/104a35c44b6f26c329659ce424886613f3824dd8) ([PR 141](https://github.com/adamsrnmsu/ferrofire/pull/141))

- _(opc)_ serve a status node for each RTU (1 ok, 0 lost) (#132) [_(6e77a7d)_](https://github.com/adamsrnmsu/ferrofire/commit/6e77a7da3f86d7c2d3e8b275835a8f38a38abeb2) ([PR 132](https://github.com/adamsrnmsu/ferrofire/pull/132))

- _(top)_ top --opc shows the nodes of an OPC UA server (#129) [_(1d2aa7b)_](https://github.com/adamsrnmsu/ferrofire/commit/1d2aa7b7a7239971aeb9144fc817722d56170346) ([PR 129](https://github.com/adamsrnmsu/ferrofire/pull/129))

- _(modbus)_ serial line keys and RTU framing (#118) [_(02daab4)_](https://github.com/adamsrnmsu/ferrofire/commit/02daab452936fb94d2afd093f8b52856ae3cdcb2) ([PR 118](https://github.com/adamsrnmsu/ferrofire/pull/118))

- _(studio)_ let the impact plot switch between page and server history (#113) [_(95e6196)_](https://github.com/adamsrnmsu/ferrofire/commit/95e6196de9e1f9fbf19be6f54404b6df13fb1b72) ([PR 113](https://github.com/adamsrnmsu/ferrofire/pull/113))

- _(ladder)_ P and N edge contacts (#116) [_(52a889d)_](https://github.com/adamsrnmsu/ferrofire/commit/52a889de881cf9173e09a32507b7cf60aef4fc2e) ([PR 116](https://github.com/adamsrnmsu/ferrofire/pull/116))

- _(studio)_ derive field device points from the infrastructure table (#112) [_(f1f5ed0)_](https://github.com/adamsrnmsu/ferrofire/commit/f1f5ed0a8c7469d69ee93865cf7e21d703e7db7d) ([PR 112](https://github.com/adamsrnmsu/ferrofire/pull/112))

- _(studio)_ reach key host/protocol for a protocol port (#108) [_(419f797)_](https://github.com/adamsrnmsu/ferrofire/commit/419f7977365fcf6d0c2f8b918234826799f4d794) ([PR 108](https://github.com/adamsrnmsu/ferrofire/pull/108))

- _(studio)_ bundle and explain run-only models (#107) [_(e2837cb)_](https://github.com/adamsrnmsu/ferrofire/commit/e2837cb3f9d63b81b56caf7d9525638f3a898e1f) ([PR 107](https://github.com/adamsrnmsu/ferrofire/pull/107))

- _(deploy)_ add bennu-ferrofire-amd64 recipe using the amd64 overlay (#105) [_(3863f72)_](https://github.com/adamsrnmsu/ferrofire/commit/3863f72c1773df9419534f1d028d2dac1c6422f2) ([PR 105](https://github.com/adamsrnmsu/ferrofire/pull/105))

- _(studio)_ duplicate a plc with its own ladder program (#89) [_(52cc5b6)_](https://github.com/adamsrnmsu/ferrofire/commit/52cc5b67ed8aab3960b80657f6c181f7662a2f04) ([PR 89](https://github.com/adamsrnmsu/ferrofire/pull/89))

- _(hw)_ clamp hardware outputs to each point's min and max (#78) [_(f8163cd)_](https://github.com/adamsrnmsu/ferrofire/commit/f8163cd32f8cf16fae0603e5c1208f2d3ac2bad0) ([PR 78](https://github.com/adamsrnmsu/ferrofire/pull/78))

- _(studio)_ analyze a live feeder against Range A and NormAmps (#77) [_(5944e87)_](https://github.com/adamsrnmsu/ferrofire/commit/5944e87fe5ee22b1318e3b985570e1f555ba591b) ([PR 77](https://github.com/adamsrnmsu/ferrofire/pull/77))

- _(studio)_ flag split N-1 rows and count new violations (#66) [_(7af776b)_](https://github.com/adamsrnmsu/ferrofire/commit/7af776bd2c77a815fbb5afd9eb93169edd3f2b07) ([PR 66](https://github.com/adamsrnmsu/ferrofire/pull/66))

- _(studio)_ report power limits, violations and N-1 on the live run (#65) [_(0c2448a)_](https://github.com/adamsrnmsu/ferrofire/commit/0c2448a306cea68638535e4c92320dc1b6f4a5de) ([PR 65](https://github.com/adamsrnmsu/ferrofire/pull/65))

- _(studio)_ add a Normalize select to compare plot lines on one scale (#64) [_(c0e54db)_](https://github.com/adamsrnmsu/ferrofire/commit/c0e54db10e3e08ce8053195a529909138e5a938f) ([PR 64](https://github.com/adamsrnmsu/ferrofire/pull/64))

- _(studio)_ pick plot tags by group and expand or pop out the plots (#60) [_(5212410)_](https://github.com/adamsrnmsu/ferrofire/commit/5212410b6bd316ee11880ba60c26039b8253c315) ([PR 60](https://github.com/adamsrnmsu/ferrofire/pull/60))

- _(waterway)_ hold the boat mid-chamber while the lock fills or drains (#58) [_(39d0886)_](https://github.com/adamsrnmsu/ferrofire/commit/39d08868be61df4dc880e7a0d230761d4174298b) ([PR 58](https://github.com/adamsrnmsu/ferrofire/pull/58))

- _(opc)_ add ferrofire opc, an OPC UA gateway, and show it in Studio (#56) [_(4bacaea)_](https://github.com/adamsrnmsu/ferrofire/commit/4bacaea3604d91b06bd44f55d57518a5355c9850) ([PR 56](https://github.com/adamsrnmsu/ferrofire/pull/56))

- _(studio)_ show a SCEPTRE range and test and write its field devices (#55) [_(c4ab58a)_](https://github.com/adamsrnmsu/ferrofire/commit/c4ab58a4ce2f57d3cdacd377b3734a6f1f054a34) ([PR 55](https://github.com/adamsrnmsu/ferrofire/pull/55))

- _(helics)_ a field device's command can write JSON, and run reads it (#49) [_(1bb62ea)_](https://github.com/adamsrnmsu/ferrofire/commit/1bb62eacbb21599f3285d773561cb12ab07e915a) ([PR 49](https://github.com/adamsrnmsu/ferrofire/pull/49))

### 🐛 Bug Fixes

- _(tools)_ run mutate-changed with one worker so its verdicts are true (#143) [_(dc2c74a)_](https://github.com/adamsrnmsu/ferrofire/commit/dc2c74a864f03ca8d7ce2e8e8ef49cbde0dcf05b) ([PR 143](https://github.com/adamsrnmsu/ferrofire/pull/143))

- _(dnp3)_ a landed command no longer brings a restarted RTU up (#137) [_(9dd79b7)_](https://github.com/adamsrnmsu/ferrofire/commit/9dd79b75507f7d46a159c2a0d686fb495d8bc550) ([PR 137](https://github.com/adamsrnmsu/ferrofire/pull/137))

- _(studio)_ keep range blocks visible when the range state changes (#136) [_(173d70c)_](https://github.com/adamsrnmsu/ferrofire/commit/173d70cc039d275e76d6123992150a963c2bd3aa) ([PR 136](https://github.com/adamsrnmsu/ferrofire/pull/136))

- _(studio)_ keep block sizes when the canvas redraws (#138) [_(219bcd6)_](https://github.com/adamsrnmsu/ferrofire/commit/219bcd6f6eb1aee2c29c3f20fe548f56fd7f379e) ([PR 138](https://github.com/adamsrnmsu/ferrofire/pull/138))

- _(ladder)_ TON and TOF change one scan later, as in OpenPLC (#135) [_(b7eee6c)_](https://github.com/adamsrnmsu/ferrofire/commit/b7eee6c2876d1ed94b26e495efdc358c4dbdd08e) ([PR 135](https://github.com/adamsrnmsu/ferrofire/pull/135))

- _(opc)_ send a held last change when no new change comes (#131) [_(2b358ec)_](https://github.com/adamsrnmsu/ferrofire/commit/2b358ecaa8db6e3a4b7bf36d1aee414401ef6606) ([PR 131](https://github.com/adamsrnmsu/ferrofire/pull/131))

- _(probe)_ name the make command when a --model template has no data (#126) [_(4b09314)_](https://github.com/adamsrnmsu/ferrofire/commit/4b093142938a5068c9b1582c25ef15332ae3a0e0) ([PR 126](https://github.com/adamsrnmsu/ferrofire/pull/126))

- _(fd)_ control port accepts the comma that probe write adds (#121) [_(0ff6c8b)_](https://github.com/adamsrnmsu/ferrofire/commit/0ff6c8b8454c9400d0a1eed719dbc15fc168fde2) ([PR 121](https://github.com/adamsrnmsu/ferrofire/pull/121))

- _(studio)_ impact plot clock skew, sliding window, ranked top 3 (#124) [_(bc6057d)_](https://github.com/adamsrnmsu/ferrofire/commit/bc6057dbde85f76dbb1beec63802b4f6dd0d5fd0) ([PR 124](https://github.com/adamsrnmsu/ferrofire/pull/124))

- _(ladder)_ edge contact live view, read once, edge tests (#123) [_(c17a191)_](https://github.com/adamsrnmsu/ferrofire/commit/c17a191447a066cc120a23d6d4927e5dceab8e20) ([PR 123](https://github.com/adamsrnmsu/ferrofire/pull/123))

- _(studio)_ range points follow modbus-serial and bad override lists (#122) [_(fd0bebe)_](https://github.com/adamsrnmsu/ferrofire/commit/fd0bebe062465473f45717b8f37fbb0f739b7646) ([PR 122](https://github.com/adamsrnmsu/ferrofire/pull/122))

- _(bench)_ profile scripts use the repo root and target-bench (#117) [_(662920d)_](https://github.com/adamsrnmsu/ferrofire/commit/662920dfd53e053b1fd7a98efa27db239bf2a542) ([PR 117](https://github.com/adamsrnmsu/ferrofire/pull/117))

- _(hw)_ write safe values at stop after the link was lost (#111) [_(c6d6828)_](https://github.com/adamsrnmsu/ferrofire/commit/c6d68281aaafb41ddcd66ab0897a6cf90749f594) ([PR 111](https://github.com/adamsrnmsu/ferrofire/pull/111))

- _(hw)_ watchdog wakes at the rewrite due time, stop on second signal (#94) [_(40b6a4b)_](https://github.com/adamsrnmsu/ferrofire/commit/40b6a4be2f17855cc11817cafd0c2dccfaf91cd3) ([PR 94](https://github.com/adamsrnmsu/ferrofire/pull/94))

- _(helics-fd)_ use the federate's rt_lag as the late-grant limit (#103) [_(a398287)_](https://github.com/adamsrnmsu/ferrofire/commit/a398287833ff87373e3fe0546a3342c2d8e330e5) ([PR 103](https://github.com/adamsrnmsu/ferrofire/pull/103))

- _(fd)_ send each %Q tag once on the first ladder scan (#102) [_(31d2cbb)_](https://github.com/adamsrnmsu/ferrofire/commit/31d2cbbe1a98574d84adb5ac7ca6a9eb7edc1992) ([PR 102](https://github.com/adamsrnmsu/ferrofire/pull/102))

- _(studio)_ name missing wire ports and bundle the diagram in memory (#101) [_(a9085e9)_](https://github.com/adamsrnmsu/ferrofire/commit/a9085e97342daf1822b710ebb9a0fa642858889a) ([PR 101](https://github.com/adamsrnmsu/ferrofire/pull/101))

- _(studio)_ renumber headings so axe heading-order passes (#100) [_(313f5ee)_](https://github.com/adamsrnmsu/ferrofire/commit/313f5eef0252aec27f2996fd21dea3e677ade462) ([PR 100](https://github.com/adamsrnmsu/ferrofire/pull/100))

- _(studio)_ send dt and refresh text for run-only models (#91) [_(cba958f)_](https://github.com/adamsrnmsu/ferrofire/commit/cba958f9a9c538f0483f41a1a2c2da461d727b86) ([PR 91](https://github.com/adamsrnmsu/ferrofire/pull/91))

- _(studio)_ keep hardware dialog text dark in light theme (#88) [_(ed9bf18)_](https://github.com/adamsrnmsu/ferrofire/commit/ed9bf18251e1ba558af4c919c1d11dd5717e86b0) ([PR 88](https://github.com/adamsrnmsu/ferrofire/pull/88))

- _(studio)_ stop ladder slots at a branch edge from overlapping (#87) [_(8c19667)_](https://github.com/adamsrnmsu/ferrofire/commit/8c1966728eb5f7c90336dd7c38d8d090cb876b51) ([PR 87](https://github.com/adamsrnmsu/ferrofire/pull/87))

- _(fd)_ an answer for a replaced write leaves an equal queued write (#85) [_(1fbe0f1)_](https://github.com/adamsrnmsu/ferrofire/commit/1fbe0f15730b56e9cb1f75f33d64e9339caab5bc) ([PR 85](https://github.com/adamsrnmsu/ferrofire/pull/85))

- _(cli)_ name the make command when template data is missing (#90) [_(47c6d17)_](https://github.com/adamsrnmsu/ferrofire/commit/47c6d17fd113884a7f821d793eadf538aa26389a) ([PR 90](https://github.com/adamsrnmsu/ferrofire/pull/90))

- _(studio)_ Escape closes the Arrange menu (#86) [_(f36836f)_](https://github.com/adamsrnmsu/ferrofire/commit/f36836f7e8a1c60e6feb7d9373cd4cbdc0e1272d) ([PR 86](https://github.com/adamsrnmsu/ferrofire/pull/86))

- _(opc)_ resolve a host name in opc_endpoint (#84) [_(99f84e8)_](https://github.com/adamsrnmsu/ferrofire/commit/99f84e88b22f6d5c62da3195637cc512390c7c1c) ([PR 84](https://github.com/adamsrnmsu/ferrofire/pull/84))

- _(studio)_ rename on import when a pou name is not valid (#82) [_(a2c8d63)_](https://github.com/adamsrnmsu/ferrofire/commit/a2c8d63a9ea131a147b129f272e21592e684dc38) ([PR 82](https://github.com/adamsrnmsu/ferrofire/pull/82))

- _(ibr)_ reject bad inverter limits and lag at load (#81) [_(f3b6d4b)_](https://github.com/adamsrnmsu/ferrofire/commit/f3b6d4bfa26d95fc5f76cc1463564817db981df1) ([PR 81](https://github.com/adamsrnmsu/ferrofire/pull/81))

- _(studio)_ clear shown state on range connect (#79) [_(e53c25d)_](https://github.com/adamsrnmsu/ferrofire/commit/e53c25d3c659a66a7341f53bd5ce9b964e632091) ([PR 79](https://github.com/adamsrnmsu/ferrofire/pull/79))

- _(opc)_ round write ties to even and resolve RTU hostnames (#75) [_(20c12ac)_](https://github.com/adamsrnmsu/ferrofire/commit/20c12ac43d7d2d33822d052afe6a5414fe7b2e69) ([PR 75](https://github.com/adamsrnmsu/ferrofire/pull/75))

- _(studio)_ reset plot group, test popup toast, arrow-key tabs (#71) [_(ed1a51c)_](https://github.com/adamsrnmsu/ferrofire/commit/ed1a51c7fb82a013954566d9e7da8126b2e6412e) ([PR 71](https://github.com/adamsrnmsu/ferrofire/pull/71))

- _(power)_ re-solve from the schedule, not the last solved PG (#70) [_(e508d78)_](https://github.com/adamsrnmsu/ferrofire/commit/e508d780175c9bc79d4c3ac371c517e3d4d56bc5) ([PR 70](https://github.com/adamsrnmsu/ferrofire/pull/70))

- _(studio)_ polish the Analyze panel for screen readers (#69) [_(eb97c09)_](https://github.com/adamsrnmsu/ferrofire/commit/eb97c0971b0e28ec0633679613c6343886f2d40a) ([PR 69](https://github.com/adamsrnmsu/ferrofire/pull/69))

- _(power)_ compare N-1 violations to the base on the same terms (#68) [_(e8b6549)_](https://github.com/adamsrnmsu/ferrofire/commit/e8b654959b4e4d05384cb451d242d2934a23b003) ([PR 68](https://github.com/adamsrnmsu/ferrofire/pull/68))

- _(studio)_ run one N-1 at a time and test the analyze edge cases (#67) [_(48d8139)_](https://github.com/adamsrnmsu/ferrofire/commit/48d8139c02e7c382815e0cec8ca19ed63c31313d) ([PR 67](https://github.com/adamsrnmsu/ferrofire/pull/67))

- _(dnp3)_ stop restarted RTU points from showing as Good readings (#59) [_(53bff39)_](https://github.com/adamsrnmsu/ferrofire/commit/53bff39652ddeaacd51f97f6958fe34951adbf9b) ([PR 59](https://github.com/adamsrnmsu/ferrofire/pull/59))

- _(fuzz)_ build fuzz targets without studio and opcua to link on arm64 (#57) [_(2f9661a)_](https://github.com/adamsrnmsu/ferrofire/commit/2f9661a1c3e013d721ac596dc08b34569a32015c) ([PR 57](https://github.com/adamsrnmsu/ferrofire/pull/57))

- _(deps)_ bump serde_json to 1.0.157 (RUSTSEC-2026-0649, -0650, -0659) and yanked serde to 1.0.230 (#53) [_(efcd572)_](https://github.com/adamsrnmsu/ferrofire/commit/efcd572f9af64f99e65894c32d443eab0de1e4c3) ([PR 53](https://github.com/adamsrnmsu/ferrofire/pull/53))

- _(deps)_ bump yanked pin-project-lite 0.2.17 to 0.2.19 (#50) [_(83e4e1d)_](https://github.com/adamsrnmsu/ferrofire/commit/83e4e1d3443a4efa37384dfbfbc078f182e7005e) ([PR 50](https://github.com/adamsrnmsu/ferrofire/pull/50))

### ⚡ Performance

- _(fd)_ park the event log writer while its queue is empty (#72) [_(1269af1)_](https://github.com/adamsrnmsu/ferrofire/commit/1269af1601bc10598335164ec5a069f247bc4b6d) ([PR 72](https://github.com/adamsrnmsu/ferrofire/pull/72))

- _(fd)_ one store lock per Modbus read, event log on a writer thread, one-server device on current_thread (#54) [_(51cc682)_](https://github.com/adamsrnmsu/ferrofire/commit/51cc682b26a6f0e1e00a28ee440a7a5895829385) ([PR 54](https://github.com/adamsrnmsu/ferrofire/pull/54))

### 📚 Documentation

- _(opc)_ FUXA number tags cannot write before the first value (#130) [_(9833d80)_](https://github.com/adamsrnmsu/ferrofire/commit/9833d80b0eec9ab75bf8e456abdf92664bd1bec6) ([PR 130](https://github.com/adamsrnmsu/ferrofire/pull/130))

- _(opc)_ add the OPC UA gateway page, protocol rows and changelog (#128) [_(0196b2d)_](https://github.com/adamsrnmsu/ferrofire/commit/0196b2d6b3b90371a3aa3def0fc750ba8f960493) ([PR 128](https://github.com/adamsrnmsu/ferrofire/pull/128))

- _(studio)_ note unmerged app commit for alert in infrastructures.yaml (#127) [_(ff69cd9)_](https://github.com/adamsrnmsu/ferrofire/commit/ff69cd90085e9751a208f3845f526b3f03c47eec) ([PR 127](https://github.com/adamsrnmsu/ferrofire/pull/127))

- _(hil)_ fix reconnect_on_stop scope, stop bound, safe-value log (#120) [_(417be3a)_](https://github.com/adamsrnmsu/ferrofire/commit/417be3a7fb19e1179baf8a36b9063db943d581b4) ([PR 120](https://github.com/adamsrnmsu/ferrofire/pull/120))

- _(bench)_ field-device channels, one process with N Modbus servers vs N processes (#52) [_(d155a98)_](https://github.com/adamsrnmsu/ferrofire/commit/d155a986cf103eafb4428aeae6e98eb541f9a44f) ([PR 52](https://github.com/adamsrnmsu/ferrofire/pull/52))

### 🧪 Testing

- _(dnp3)_ pin that an RTU with output points only is always up (#139) [_(1c26ef8)_](https://github.com/adamsrnmsu/ferrofire/commit/1c26ef8ee090c768e93c27238664d6e64e025171) ([PR 139](https://github.com/adamsrnmsu/ferrofire/pull/139))

- _(ladder)_ compare timers, counters and edges with firstscan (#134) [_(08bbb1b)_](https://github.com/adamsrnmsu/ferrofire/commit/08bbb1ba4191aff8fa662d2944e05844e57a041b) ([PR 134](https://github.com/adamsrnmsu/ferrofire/pull/134))

- _(bench)_ check the verdict follows the rule, not that it passes (#133) [_(57ef517)_](https://github.com/adamsrnmsu/ferrofire/commit/57ef517643c00ce5b5152dd7ebeca168da6e3527) ([PR 133](https://github.com/adamsrnmsu/ferrofire/pull/133))

- stop flaky helics and transport tests from hanging (#125) [_(21d221e)_](https://github.com/adamsrnmsu/ferrofire/commit/21d221e5548b6f1f418c4618502e9636ec9b973a) ([PR 125](https://github.com/adamsrnmsu/ferrofire/pull/125))

- _(studio)_ e2e specs for lesson reset and the tutor panel (#109) [_(5909319)_](https://github.com/adamsrnmsu/ferrofire/commit/5909319ba1c0e86efcfe1514dba6b7354747ebcb) ([PR 109](https://github.com/adamsrnmsu/ferrofire/pull/109))

- _(studio)_ add a Playwright spec for the New from template dialog (#110) [_(ebae00f)_](https://github.com/adamsrnmsu/ferrofire/commit/ebae00f44ce03435f05d1f61dd21cf38bc922394) ([PR 110](https://github.com/adamsrnmsu/ferrofire/pull/110))

- _(fd)_ run the studio TC6 export on a field device (#104) [_(488b07b)_](https://github.com/adamsrnmsu/ferrofire/commit/488b07b4a3661be693cdd95d6f5a8f8fc5829979) ([PR 104](https://github.com/adamsrnmsu/ferrofire/pull/104))

- _(studio)_ cover the plc node ladder button in vitest (#98) [_(bccd86b)_](https://github.com/adamsrnmsu/ferrofire/commit/bccd86bed9cac8c78ea7803d99b0b25d8ac4e289) ([PR 98](https://github.com/adamsrnmsu/ferrofire/pull/98))

- _(power)_ check a phase shifter on a branch with line charging (#97) [_(8478f86)_](https://github.com/adamsrnmsu/ferrofire/commit/8478f86e45b274e708076ec20941aae2804d8017) ([PR 97](https://github.com/adamsrnmsu/ferrofire/pull/97))

- _(studio)_ ladder dialog shows a failed export (#99) [_(5cbc8e1)_](https://github.com/adamsrnmsu/ferrofire/commit/5cbc8e142c11fcda9f297e22e5aa38b71b4668d1) ([PR 99](https://github.com/adamsrnmsu/ferrofire/pull/99))

- _(hw)_ check decode and encode against an independent codec (#96) [_(3e73d17)_](https://github.com/adamsrnmsu/ferrofire/commit/3e73d170cf25102fc7c5be71490a4ca6e055196a) ([PR 96](https://github.com/adamsrnmsu/ferrofire/pull/96))

- _(verify)_ closed-form check for single-bus islands (#95) [_(29d2280)_](https://github.com/adamsrnmsu/ferrofire/commit/29d2280841df1288f1b74991d0decc4e38596531) ([PR 95](https://github.com/adamsrnmsu/ferrofire/pull/95))

- _(diagram)_ check branch p_from and q_from against the solver (#93) [_(f73fecc)_](https://github.com/adamsrnmsu/ferrofire/commit/f73fecc1dbdf32f05e149034e841c24ce4867bca) ([PR 93](https://github.com/adamsrnmsu/ferrofire/pull/93))

- _(import)_ check a baseMVA 50 import against the PYPOWER golden (#92) [_(b78b809)_](https://github.com/adamsrnmsu/ferrofire/commit/b78b809a59bcd9318e6cac8506b31faedc2db168) ([PR 92](https://github.com/adamsrnmsu/ferrofire/pull/92))

- fix two flaky studio range tests (#83) [_(8d88ef2)_](https://github.com/adamsrnmsu/ferrofire/commit/8d88ef2324cc1346889b405cca78907da556beb0) ([PR 83](https://github.com/adamsrnmsu/ferrofire/pull/83))

- _(opc)_ resend a write the Python gateway lost to a stale echo (#76) [_(807042c)_](https://github.com/adamsrnmsu/ferrofire/commit/807042c88184ae41df6e3a8326c391f86adc2d8c) ([PR 76](https://github.com/adamsrnmsu/ferrofire/pull/76))

- _(opc)_ add make opc-parity against the Python gateway (#74) [_(3e363c2)_](https://github.com/adamsrnmsu/ferrofire/commit/3e363c22c2feb1784653503e655e06bb4cfc14a1) ([PR 74](https://github.com/adamsrnmsu/ferrofire/pull/74))

- _(opc)_ add make opc-e2e with an asyncua 2.1.0 client (#73) [_(b1a01aa)_](https://github.com/adamsrnmsu/ferrofire/commit/b1a01aaa051c93a23760f4a26e887876f1db47cd) ([PR 73](https://github.com/adamsrnmsu/ferrofire/pull/73))

- stop flaky Rust and Studio e2e tests from failing under load (#63) [_(5e00d1d)_](https://github.com/adamsrnmsu/ferrofire/commit/5e00d1dfdd29f587a35c6c3c4098aad1c1e727b3) ([PR 63](https://github.com/adamsrnmsu/ferrofire/pull/63))

- _(nextest)_ run HELICS tests one at a time in local make crap too (#62) [_(6375b7e)_](https://github.com/adamsrnmsu/ferrofire/commit/6375b7e8546401fea72e4893506dc62017dc3620) ([PR 62](https://github.com/adamsrnmsu/ferrofire/pull/62))

- _(opc)_ check the gateway against the Python self-test scenarios (#61) [_(8b7f8a3)_](https://github.com/adamsrnmsu/ferrofire/commit/8b7f8a384bd3400d939c0321ab12b4c1daea35ef) ([PR 61](https://github.com/adamsrnmsu/ferrofire/pull/61))

### 🧹 Chore

- ignore modbus server logs left in the repo root (#80) [_(6b19cc6)_](https://github.com/adamsrnmsu/ferrofire/commit/6b19cc6e713400cab852feaf982b83df39d7d370) ([PR 80](https://github.com/adamsrnmsu/ferrofire/pull/80))

### ⏩ CI/CD

- _(e2e)_ keep Playwright traces of failed runs (#119) [_(06bbc97)_](https://github.com/adamsrnmsu/ferrofire/commit/06bbc97b8e8af700ab56fff92c3c18657b05a27f) ([PR 119](https://github.com/adamsrnmsu/ferrofire/pull/119))

- run the studio browser tests on pull requests (#106) [_(1affc91)_](https://github.com/adamsrnmsu/ferrofire/commit/1affc912ff6409d7fdc3a1a8bab8fd76cf4ce3ba) ([PR 106](https://github.com/adamsrnmsu/ferrofire/pull/106))

### ⚙️ Miscellaneous Tasks

- _(docker)_ pin tree-sitter for crapper and mutator (#140) [_(fcfaafc)_](https://github.com/adamsrnmsu/ferrofire/commit/fcfaafc40a155a25a275a9cb47bd47b3303a0240) ([PR 140](https://github.com/adamsrnmsu/ferrofire/pull/140))

- _(bench)_ run bench runners on the build volume (#114) [_(68bf041)_](https://github.com/adamsrnmsu/ferrofire/commit/68bf0419801b51a38224073a56e9bbe583af2adf) ([PR 114](https://github.com/adamsrnmsu/ferrofire/pull/114))

- make mutate-changed mutates only changed src lines, coverage off [_(a0b6813)_](https://github.com/adamsrnmsu/ferrofire/commit/a0b68134aefa4cd7ad18a0873d6e59caa1b57b39)

# Unreleased

### 🚀 Features

- _(opc)_ `ferrofire opc`: an OPC UA gateway for Modbus and DNP3 RTUs, a client (`ls`, `read`, `write`), `ferrofire top --opc` and a Studio range host ([docs](docs/opc-gateway.md))

### 🐛 Bug Fixes

- _(ladder)_ TON and TOF `Q` and `ET` now change one scan later, as in OpenPLC. The scan where `IN` changes starts the time and adds none

# [2026.12.2](https://github.com/adamsrnmsu/ferrofire/compare/v2026.12.1...v2026.12.2) - 2026-12-02

### 🚀 Features

- sensor, actuator and belt blocks with named faults; studio plot filter, double-click to parameters, block menu [_(2d6355c)_](https://github.com/adamsrnmsu/ferrofire/commit/2d6355c9ec62fc1c1fab1395b9eabaaa35d1be9e) ([PR 47](https://github.com/adamsrnmsu/ferrofire/pull/47))

- _(fd)_ field devices run studio ladder programs [_(f672505)_](https://github.com/adamsrnmsu/ferrofire/commit/f672505bdfda957a525ffac6033f56748db93b86) ([PR 45](https://github.com/adamsrnmsu/ferrofire/pull/45))

### 🐛 Bug Fixes

- _(ci)_ hand a restored grammar back to root; SCPI test ports by nextest slot [_(bfe56e3)_](https://github.com/adamsrnmsu/ferrofire/commit/bfe56e307bd89ee6c83adbf23a845679c27edabd) ([PR 46](https://github.com/adamsrnmsu/ferrofire/pull/46))

- _(ci)_ main CI is red since the grammar cache: own the grammar before saving it, no hashFiles in if [_(04c1d38)_](https://github.com/adamsrnmsu/ferrofire/commit/04c1d381d46177918411194977326f7c51965b3a) ([PR 44](https://github.com/adamsrnmsu/ferrofire/pull/44))

- _(ci)_ cache prune removes matching directories whole and can never fail a gate job [_(d43bce5)_](https://github.com/adamsrnmsu/ferrofire/commit/d43bce5a2688c7860918bf1bfc321e08f039f97a) ([PR 34](https://github.com/adamsrnmsu/ferrofire/pull/34))

### 📚 Documentation

- README as a short homepage with studio screenshots; docs aligned with the code and published to GitHub Pages [_(82a28c6)_](https://github.com/adamsrnmsu/ferrofire/commit/82a28c6bce735e64bc720709938ca0ada6f873f2) ([PR 35](https://github.com/adamsrnmsu/ferrofire/pull/35))

- drop the remaining Tennessee Eastman mentions from the templates and lessons plans [_(2e6ad45)_](https://github.com/adamsrnmsu/ferrofire/commit/2e6ad45f97eb9c10018775875a13bd9812c77d07) ([PR 32](https://github.com/adamsrnmsu/ferrofire/pull/32))

### 🧪 Testing

- _(helics)_ fd_helics gives every broker a fresh port, so the second exchange cannot join the first one's core [_(af9a8b1)_](https://github.com/adamsrnmsu/ferrofire/commit/af9a8b1bef7ef2205122e20d7bd73ec06de016dd) ([PR 38](https://github.com/adamsrnmsu/ferrofire/pull/38))

- _(studio)_ run_steps_in_real_time allows 1e-9 of float slack on the 1.2 s bound [_(36b3476)_](https://github.com/adamsrnmsu/ferrofire/commit/36b3476859ebb09b61abe67a5784cbc4382f6c4a) ([PR 36](https://github.com/adamsrnmsu/ferrofire/pull/36))

### ⏩ CI/CD

- run HELICS tests one at a time under nextest; kill a test hung past 5 minutes [_(6b6c3eb)_](https://github.com/adamsrnmsu/ferrofire/commit/6b6c3eb3390a219be4a17b349a0a07f9ab2db0d2) ([PR 48](https://github.com/adamsrnmsu/ferrofire/pull/48))

- nextest runs 8 tests at a time on the 4-core coverage runner [_(6c1c854)_](https://github.com/adamsrnmsu/ferrofire/commit/6c1c854bc076eeb14362bd0ef332b473cc4487ef) ([PR 43](https://github.com/adamsrnmsu/ferrofire/pull/43))

- a single ci-ok gate, releases wait for CI, and the macOS job stops rebuilding after its tests [_(40e3832)_](https://github.com/adamsrnmsu/ferrofire/commit/40e383279b142859f05c5bbb68da8501eee54c96) ([PR 41](https://github.com/adamsrnmsu/ferrofire/pull/41))

- faster coverage gate: rust-lld, line-tables-only debug info, cargo-nextest [_(23c335f)_](https://github.com/adamsrnmsu/ferrofire/commit/23c335fe3a007700211447c91aae07d57cf2f095) ([PR 40](https://github.com/adamsrnmsu/ferrofire/pull/40))

- keep the tree-sitter grammar in the build dir and cache it, so crapper and dryer stop downloading it every run [_(15306cf)_](https://github.com/adamsrnmsu/ferrofire/commit/15306cf34e4494ba798954568d5d2ca262d0a1a3) ([PR 39](https://github.com/adamsrnmsu/ferrofire/pull/39))

- load the ff-rust image from a cache instead of rebuilding it in every Linux job [_(2d57b7f)_](https://github.com/adamsrnmsu/ferrofire/commit/2d57b7fcd8671748cb3ae0f6465dd0a93b9e298d) ([PR 37](https://github.com/adamsrnmsu/ferrofire/pull/37))

- run the Linux gates as parallel jobs, test once, cache dependency builds, fuzz on main only [_(889d19a)_](https://github.com/adamsrnmsu/ferrofire/commit/889d19a20b4f8778e5a8e94e4d44aa20adfad917) ([PR 33](https://github.com/adamsrnmsu/ferrofire/pull/33))

# [2026.12.1](https://github.com/adamsrnmsu/ferrofire/compare/v2026.11.29...v2026.12.1) - 2026-12-01

### ❌ Breaking

_(water)_ [**breaking**]: cited spillway and weir coefficients; verify the engine against published references [_(3d778be)_](https://github.com/adamsrnmsu/ferrofire/commit/3d778be4dfc6b6d000324e70d683683b124fbccc) ([PR 26](https://github.com/adamsrnmsu/ferrofire/pull/26))

> The spillway and weir blocks now use cited discharge coefficients and the
> gate head is taken at the centreline, which changes lock-and-dam results.
>
> Verification suite (epic ferrofire-3t2), one table per area in the report:
> - power flow against MATPOWER case9/case14, pandapower, Kundur two-area,
>   closed forms, phase-shifter goldens and ACTIVSg200 (manual make tamu)
> - sparse LU against scipy splu on the case300 Jacobian
> - dynamics: RK4 order, coupling order, RoCoF, governor lag and limits,
>   scipy/python-control references and WSCC9 trip settling frequency
> - water: closed forms, EPANET tank and valve, lock-and-dam volume balance
> - islands: the rules as a spec, a brute-force check and PYPOWER per island
> - engine: finiteness, expression corners and wire formatting

> cited spillway and weir coefficients; verify the engine against published references

### 🚀 Features

- _(fd)_ run a field device as a HELICS federate [_(13053b8)_](https://github.com/adamsrnmsu/ferrofire/commit/13053b82a1551f2e96b1380c74f45ca0df854ae8) ([PR 31](https://github.com/adamsrnmsu/ferrofire/pull/31))

- _(ladder)_ plc ladder block and a ladder editor in studio [_(7d01c05)_](https://github.com/adamsrnmsu/ferrofire/commit/7d01c058977ef257c8ae00bd370d49965e838666) ([PR 30](https://github.com/adamsrnmsu/ferrofire/pull/30))

- _(studio)_ model templates and guided lessons [_(5c40992)_](https://github.com/adamsrnmsu/ferrofire/commit/5c4099206a4b22b4436b4e59e4cceea31e3a4c45) ([PR 29](https://github.com/adamsrnmsu/ferrofire/pull/29))

- _(studio)_ ibr blocks (pv, wind_turbine, battery, inverter) and an ibr-plant model [_(ad71c2b)_](https://github.com/adamsrnmsu/ferrofire/commit/ad71c2b645e60e2c5f393a44fffb65ec30c49348) ([PR 28](https://github.com/adamsrnmsu/ferrofire/pull/28))

- _(release)_ native Apple Silicon (aarch64-apple-darwin) build in releases and CI (#23) [_(c65faa4)_](https://github.com/adamsrnmsu/ferrofire/commit/c65faa467e844a5ec4b32f186a2d4e4b6746c7b2) ([PR 23](https://github.com/adamsrnmsu/ferrofire/pull/23))

### 🧪 Testing

- _(studio)_ Playwright suite for the editor, make gallery, axe and keyboard checks [_(d203287)_](https://github.com/adamsrnmsu/ferrofire/commit/d203287da400cef7d97adbb956c32b6371992106) ([PR 27](https://github.com/adamsrnmsu/ferrofire/pull/27))

### ⚙️ Miscellaneous Tasks

- put the linux build dir on a per-worktree Docker volume (ferrofire-649) [_(f3d7cf3)_](https://github.com/adamsrnmsu/ferrofire/commit/f3d7cf344dfd087d87ac7b95d01594afbf4e895b) ([PR 25](https://github.com/adamsrnmsu/ferrofire/pull/25))

# [2026.11.29](https://github.com/adamsrnmsu/ferrofire/compare/v2026.11.15...v2026.11.29) - 2026-11-29

### 🚀 Features

- _(power)_ the IEEE 8500 feeder as a ferrofire model, checked against OpenDSS; release binaries embed the studio editor [_(fd4f2de)_](https://github.com/adamsrnmsu/ferrofire/commit/fd4f2de05bafd31d21fb72258ebfa242ae966fd7) ([PR 20](https://github.com/adamsrnmsu/ferrofire/pull/20))

- _(hil)_ hardware in the loop: Modbus TCP devices in the model, a studio Hardware mode and an UNO Q loopback rig [_(2b360ee)_](https://github.com/adamsrnmsu/ferrofire/commit/2b360ee11efbe2b674d0bfdc4febd8481fad8303) ([PR 19](https://github.com/adamsrnmsu/ferrofire/pull/19))

- _(power)_ every island with a unit stays energized, with its own frequency and phase angle [_(47c3837)_](https://github.com/adamsrnmsu/ferrofire/commit/47c3837c18a32c4c1f84dd16a6f3e15f4c2a1b22) ([PR 17](https://github.com/adamsrnmsu/ferrofire/pull/17))

- _(studio)_ block-diagram studio with a server, MCP, canvas editor, water blocks and Arrange layouts (ferrofire-7ou) [_(3050066)_](https://github.com/adamsrnmsu/ferrofire/commit/3050066f36e86caf7a9a9214225088cc5c7fb559) ([PR 11](https://github.com/adamsrnmsu/ferrofire/pull/11))

- _(bacnet)_ follow ASHRAE 135 where it decides, stock where it is silent (ww-h5n, ww-awn, ww-5dy, ww-9tb, ww-o17, ww-4s8, ww-d7p, ww-ntp) [_(4ea56a9)_](https://github.com/adamsrnmsu/ferrofire/commit/4ea56a94a6813cce13a9fedf91548818301a3603) ([PR 9](https://github.com/adamsrnmsu/ferrofire/pull/9))

- _(iec104)_ IEC 60870-5-104 server and client as a compiled module (ww-vck) [_(11f6d5a)_](https://github.com/adamsrnmsu/ferrofire/commit/11f6d5a921585c490bd5431d9ac6f5ba3968599c) ([PR 5](https://github.com/adamsrnmsu/ferrofire/pull/5))

- _(modules)_ BACnet/IP server and client on bacpypes3 (ww-7mw.3) [_(39e4812)_](https://github.com/adamsrnmsu/ferrofire/commit/39e481240fca7deb854447c2bc4d5841360b5875)

- _(external)_ bennu-channel transport, device-level command interface and change datagrams (ww-7mw.3) [_(bbe9e31)_](https://github.com/adamsrnmsu/ferrofire/commit/bbe9e31c98434c8bbf3993936a0a2ab690f778e1)

- _(external)_ socket transport for ffmod/1 (ww-7mw.3) [_(671decf)_](https://github.com/adamsrnmsu/ferrofire/commit/671decfa865314558f9bb36a21cebb1b7f5b5148)

- _(external)_ module manifests serve stock <comms> elements (ww-7mw.3) [_(0f01555)_](https://github.com/adamsrnmsu/ferrofire/commit/0f01555964bbfe733fcf5a6f219b8f43c6230f0f)

- _(external)_ <external-module> over stdio with restart and stop (ww-7mw.3) [_(d200be7)_](https://github.com/adamsrnmsu/ferrofire/commit/d200be71fadf749dbc579979b0d14486973ad958)

- _(external)_ ffmod/1 session loop (ww-7mw.3) [_(9933ea6)_](https://github.com/adamsrnmsu/ferrofire/commit/9933ea668c1004c8ec24c931ae2de36a67f7131e)

- _(external)_ ffmod/1 message codec (ww-7mw.3) [_(6c97567)_](https://github.com/adamsrnmsu/ferrofire/commit/6c975678df7e5b2219d620ab75ce30ddcdd941b3)

- _(conformance)_ BACnet server golden and bacpypes3 spike (GO) [_(f26dd6d)_](https://github.com/adamsrnmsu/ferrofire/commit/f26dd6da3e34a2fd9b68f7c46fa43a53cd0b60c8)

- _(helics)_ ferrofire run as a HELICS federate (ww-7mw.4) [_(3ab55f0)_](https://github.com/adamsrnmsu/ferrofire/commit/3ab55f0c3f17de5f23ada1b274c3010a8c0b27db)

- _(bench)_ physics scenario helics-opendss, a real OpenDSS HELICS federate (ww-dkf) [_(5cc9580)_](https://github.com/adamsrnmsu/ferrofire/commit/5cc9580ccf9c9d067016a4cf23aecffdf07954f1)

- _(bench)_ bennu's OpenDSS and HELICS providers drive the field device (ww-82n) [_(32f5f18)_](https://github.com/adamsrnmsu/ferrofire/commit/32f5f1867ada3f2301814d870704930c015068c9)

- _(fd)_ IEC 61850 GOOSE subscriber <iec61850-rtu> (ww-n29) [_(fc4d798)_](https://github.com/adamsrnmsu/ferrofire/commit/fc4d7985e5f9a902c7b5763897b52ff9e3eaa956)

- _(fd)_ DNP3 over UDP for the outstation and the master (ww-8l7) [_(77e1c2f)_](https://github.com/adamsrnmsu/ferrofire/commit/77e1c2f2c6f3c0b7c3d8ae9486d9c55b8bc25309)

- _(diff)_ probe diff findings carry reg=<kind>:<address> (ww-eit) [_(5346d6a)_](https://github.com/adamsrnmsu/ferrofire/commit/5346d6a2a5fed7161a084068b0889321a3cec8f1)

- _(fd/modbus)_ --strict unit id and exception 1, --compat-wrap (ww-ik2) [_(7426604)_](https://github.com/adamsrnmsu/ferrofire/commit/742660467ce2e30338d9a3c15214af6cc0e03bf1)

- _(fd)_ serial endpoints for <modbus-server> and <dnp3-server> (ww-z5w) [_(f2e8ad1)_](https://github.com/adamsrnmsu/ferrofire/commit/f2e8ad138298cc12f7eeaf5c3412f0b9b18e1725)

- _(dnp3)_ config class/sgvar/egvar/deadband/event-buffer-size, four point tables, rejected-write and output-overflow parity (ww-ke0, ww-a7r) [_(c11feaf)_](https://github.com/adamsrnmsu/ferrofire/commit/c11feaf1e8356af257033cecce184cc030b32cf8)

- _(fd)_ serial endpoints for the Modbus client and DNP3 master (ww-y5q) [_(fd3ba7b)_](https://github.com/adamsrnmsu/ferrofire/commit/fd3ba7b18a211a3790254493eb0552853cecb6e5)

- _(fd)_ DNP3 outstation follows bennu v2026.11.03 (output status, class 0 default, ASSIGN_CLASS) [_(8714d4f)_](https://github.com/adamsrnmsu/ferrofire/commit/8714d4fdfe876e3448f63099571b35fc2e3caf4e)

- _(fd)_ modbus fep mode writes contiguous outputs as one FC15/FC16; fep checks the write echo (ww-f05, ww-3oa) [_(0312e5a)_](https://github.com/adamsrnmsu/ferrofire/commit/0312e5ad1fa4c0a0989cf552490b501e9d4d5d8f)

- _(fd)_ DNP3 master fep mode [_(2246854)_](https://github.com/adamsrnmsu/ferrofire/commit/2246854cf40b52073cd500f9f0546e76d23ec8d3)

- _(fd)_ DNP3 master, bennu mode [_(b508873)_](https://github.com/adamsrnmsu/ferrofire/commit/b5088731eec4b696b2920bfbc2f3da14f6931262)

- _(fd)_ DNP3 master request and response codec [_(d06cf38)_](https://github.com/adamsrnmsu/ferrofire/commit/d06cf38742676c97417aad6d855d03de9c4adbdb)

- _(fd)_ Modbus client fep mode: polling, write-down, status [_(4fa7763)_](https://github.com/adamsrnmsu/ferrofire/commit/4fa7763ce6ab87c4c7a516d9f0fe956dc4dc78c5)

- _(fd)_ Modbus client, bennu mode [_(fb68e96)_](https://github.com/adamsrnmsu/ferrofire/commit/fb68e969b9574986598af6ba3a5a472957ec5c71)

- _(fd)_ client mode, fep keys and the echo rule [_(794c6e0)_](https://github.com/adamsrnmsu/ferrofire/commit/794c6e0eed9fd59d09bd4e7ee3605b81dffac038)

- _(fd)_ bennu command interface (ZMTP REP) [_(1b217f8)_](https://github.com/adamsrnmsu/ferrofire/commit/1b217f8ad0e3b92e8f63dac7bdeca50c6c5c1be8)

- _(conformance)_ follow scpi-parser's VXI-11 instrument too (ww-5w0) [_(8d7e132)_](https://github.com/adamsrnmsu/ferrofire/commit/8d7e132e9608548cf0c6cb62c082d7cb9d98d135)

- _(scpi)_ <scpi-client> polls an instrument and sets it from <logic> (ww-otj.88) [_(18285b6)_](https://github.com/adamsrnmsu/ferrofire/commit/18285b6eb9cd1fec46a2cb5b22ec9b0086a04899)

### 🐛 Bug Fixes

- _(modbus)_ answer unserved functions with exception 1 by default [_(d1c3f90)_](https://github.com/adamsrnmsu/ferrofire/commit/d1c3f90b3ed556d62ce85422d03d62045ceb41ef) ([PR 10](https://github.com/adamsrnmsu/ferrofire/pull/10))

- _(model)_ refuse writes to the slack generator's mw [_(64e503e)_](https://github.com/adamsrnmsu/ferrofire/commit/64e503e011fb50b61ba4d7eb70959f359d074f24) ([PR 18](https://github.com/adamsrnmsu/ferrofire/pull/18))

- _(studio)_ minor server findings (token, content-type, MCP conflicts, workspace, arrange off the lock) [_(a27bb62)_](https://github.com/adamsrnmsu/ferrofire/commit/a27bb62cd341ebe30d8559165eb59fd9018fd08b) ([PR 16](https://github.com/adamsrnmsu/ferrofire/pull/16))

- _(layout)_ flow draws lock-and-dam as a river, not a tall column [_(ed46c47)_](https://github.com/adamsrnmsu/ferrofire/commit/ed46c47ea0b2ba37e056295cb4e408b7c4a72c4f)

- _(infra)_ parallel container builds, per-process test ports, a responsive command interface and a CRAP gate that names the failing test [_(e0e4673)_](https://github.com/adamsrnmsu/ferrofire/commit/e0e46734ac0426e36ad4ff34aaa283f13267c29f) ([PR 12](https://github.com/adamsrnmsu/ferrofire/pull/12))

- _(iec104)_ follow-ups: per-frame GI deadline, stock %g floats, stall tests, shared FEP redial (ww-kws, ww-hjd, ww-aph, ww-1kj) [_(33d63ca)_](https://github.com/adamsrnmsu/ferrofire/commit/33d63caeed2d80076f07c6ff22e58ba9808454ef) ([PR 8](https://github.com/adamsrnmsu/ferrofire/pull/8))

- _(tests)_ one free_port for every test binary, no more bind(:0) port picks (ww-1mu) [_(4514304)_](https://github.com/adamsrnmsu/ferrofire/commit/45143044e0a40ddd6d68a275a78476bceb3e3efb) ([PR 7](https://github.com/adamsrnmsu/ferrofire/pull/7))

- _(tests)_ make CI reliable: race-free test setup, helics exit, fuzz build (ww-5u5, ww-20t, ww-d0q) [_(dfffe7e)_](https://github.com/adamsrnmsu/ferrofire/commit/dfffe7ed83290c101967652c54285a7f73e98ed5) ([PR 6](https://github.com/adamsrnmsu/ferrofire/pull/6))

- _(external)_ accept a large ready line; review fixes to docs and tag warnings (ww-7mw.3) [_(315af9f)_](https://github.com/adamsrnmsu/ferrofire/commit/315af9fae5ed0d3932ab6e6c39db53c1f22e6c33)

- _(external)_ manifest-served clients declare their points; BACnet client matches stock scan (ww-7mw.3) [_(d64de6a)_](https://github.com/adamsrnmsu/ferrofire/commit/d64de6acdeac5fc83fb74a60b48f7748cb48fb36)

- _(config)_ external tag wins over an internal one of the same name, as stock does (ww-7mw.3) [_(df2af89)_](https://github.com/adamsrnmsu/ferrofire/commit/df2af89895f2d938dc760d4422dfbd9cd53263ad)

- _(config)_ accept a tag defined twice with the same kind, as stock does (ww-7mw.3) [_(2802b6f)_](https://github.com/adamsrnmsu/ferrofire/commit/2802b6fe74085bc34fcf307bcf75537083e63c1c)

- _(external)_ socket transport backoff, stale-file and replacement handling (ww-7mw.3) [_(e72fbce)_](https://github.com/adamsrnmsu/ferrofire/commit/e72fbce89353ed7fa7e15b7080109ee135c6a045)

- _(external)_ wait only for external modules on stop; reset the backoff on ready [_(ee68344)_](https://github.com/adamsrnmsu/ferrofire/commit/ee68344302ef6cbdbd16eeb6e2acf3562dedc185)

- _(external)_ keep a client output write pending until the module's sent [_(38a5f58)_](https://github.com/adamsrnmsu/ferrofire/commit/38a5f5863e87f6286c9ee68a659553117059fe73)

- _(datagram)_ accept a body without the trailing comma, as stock does (ww-9o1) [_(1ea5d66)_](https://github.com/adamsrnmsu/ferrofire/commit/1ea5d668b9f3d99369b36f19583f72ece314bda4)

- _(test)_ listening() reads the socket table instead of connecting (ww-s34) [_(87ef04b)_](https://github.com/adamsrnmsu/ferrofire/commit/87ef04b30386f2e0b695ef6ee0db3664938aaea2)

- _(probe)_ review fixes to the stale tick and the listener (ww-90b, ww-21o) [_(37e5c1e)_](https://github.com/adamsrnmsu/ferrofire/commit/37e5c1eecd885dd2055915b0bf58b643402aa207)

- _(probe)_ READ has no trailing comma; read the stock provider's bare single-tag reply (ww-1df.25) [_(91be3e5)_](https://github.com/adamsrnmsu/ferrofire/commit/91be3e5fc5c06ba067025e6216353f121ba49bd0)

- _(probe)_ bind the datagram listener with SO_REUSEADDR/SO_REUSEPORT (ww-21o) [_(96607c6)_](https://github.com/adamsrnmsu/ferrofire/commit/96607c64be19e46d32c4aea016330a8eff7fd335)

- _(probe)_ watch ages tags on a timer so a silent stream goes STALE (ww-90b) [_(14c2ccb)_](https://github.com/adamsrnmsu/ferrofire/commit/14c2ccb694f35754aa0dc6f7cb2fa5c552f7a6b6)

- _(conformance)_ move dnp3 smoke, elastic run and docs to ffc-stock image on Docker Desktop (ww-wn8) [_(7c8d492)_](https://github.com/adamsrnmsu/ferrofire/commit/7c8d492212219f134fedf537d999a8f9430280a6)

- _(top)_ --stream --once fails in ~4 s when the provider cannot confirm --tags (ww-xzh) [_(994b151)_](https://github.com/adamsrnmsu/ferrofire/commit/994b15187ba60d25c83ba378d90f3faa27bb674a)

- _(bench)_ skip cross-* result directories parse_dir cannot read, so make charts imports control_report again (ww-kjc) [_(a99cec1)_](https://github.com/adamsrnmsu/ferrofire/commit/a99cec19a533d00f294a8e20c67de71cb2de08e3)

- _(test)_ until() allows 3x for the llvm-cov build; conformance peers follow CONF_NAME [_(9b48fb4)_](https://github.com/adamsrnmsu/ferrofire/commit/9b48fb44b418af6ac6776a592924a57a6030e966)

- _(dnp3)_ output events, stock's read tables, and the master's link replies, sequence and overflow log [_(48576f5)_](https://github.com/adamsrnmsu/ferrofire/commit/48576f59cad9e55607d20771fbf7f3f5301d5512)

- _(fd)_ modbus write fallback on exception 3, u16 overflow in group, echo after sent_ok (ww-a12) [_(c2fea73)_](https://github.com/adamsrnmsu/ferrofire/commit/c2fea73c9c24e79c8738b1102a7a42b3d0a025c0)

- _(fd)_ DNP3 master: fep status read, bounded commands, link layer as opendnp3 [_(5d618e5)_](https://github.com/adamsrnmsu/ferrofire/commit/5d618e56024eb747c975eca73c4c7f4e35416bae)

- _(test)_ gt page test took ports up front and raced the child's bind [_(b41d6b7)_](https://github.com/adamsrnmsu/ferrofire/commit/b41d6b7da5806aa85875440e9452d73ca649bb96)

- _(fd)_ compare-and-queue so a poll cannot overwrite a protocol write (ww-3oa) [_(2773f47)_](https://github.com/adamsrnmsu/ferrofire/commit/2773f47fedb381dac47530565079e066112dcf08)

- _(fd)_ review findings in the clients' command parser and echo path [_(7270160)_](https://github.com/adamsrnmsu/ferrofire/commit/72701604d5d7c86837c62b7f80bd887c79f787de)

- _(make)_ conformance targets rebuild the linux DUT first (ww-tyc) [_(0d6e84f)_](https://github.com/adamsrnmsu/ferrofire/commit/0d6e84f998ab48efe3f9bb7fb3ac2ddf539e9879)

- _(scpi)_ a query answer is written only when its tag holds something else (ww-2io) [_(8b30e98)_](https://github.com/adamsrnmsu/ferrofire/commit/8b30e985b8e19a7a072f7671da2d32c0d87bffa0)

- _(scpi)_ a target host with a slash is refused, so tcp://h:5025 is an error (ww-otj.88) [_(38f7499)_](https://github.com/adamsrnmsu/ferrofire/commit/38f7499779fe5e9931a05c2191c133601ab47b8b)

### 🚜 Refactor

- _(fd/modbus)_ scale and scale_wrap share scaled(), the one-rounding slope*v+intercept (ww-ik2) [_(052be0b)_](https://github.com/adamsrnmsu/ferrofire/commit/052be0b5aa113828bd5e8447b4abd35fbbe2ab86)

- _(fd)_ modbus client write runs within the CRAP gate (ww-f05) [_(f2ada0d)_](https://github.com/adamsrnmsu/ferrofire/commit/f2ada0d4d76633212637967c189547d3f5c76d54)

- _(fd)_ client code within the CRAP and dryer gates [_(42969b3)_](https://github.com/adamsrnmsu/ferrofire/commit/42969b30429106b63bb8af76ef497b9789fc6af7)

- _(fd)_ share the reconnect backoff and EventLog::say; Link from any Wire (ww-otj.88) [_(b44a89b)_](https://github.com/adamsrnmsu/ferrofire/commit/b44a89b3a92dbe4fc34968a5ba66c50de97dcddf)

### 📚 Documentation

- _(external)_ ffmod/1 reference, BACnet conformance (ww-7mw.3) [_(cd6b21e)_](https://github.com/adamsrnmsu/ferrofire/commit/cd6b21e978c7ce1cc5bc32ecbb076610dc826a25)

- _(external)_ ffmod/1 gains a client-role sent message; unknown types are logged [_(fd638d0)_](https://github.com/adamsrnmsu/ferrofire/commit/fd638d0a0aecda8ade695518700fb912f9bf53ed)

- external modules plan amended after the c104 spike (ww-7mw.3) [_(eb01a74)_](https://github.com/adamsrnmsu/ferrofire/commit/eb01a74edfaf59ba169437f124e860d7e7c22b92)

- _(iec104)_ c104 spike finds no way to match stock GI with commandable outputs [_(6ea07e9)_](https://github.com/adamsrnmsu/ferrofire/commit/6ea07e94a125db12ce58942da15dffc4d4b7bebc)

- design and plan for external protocol modules (ww-7mw.3) [_(41ffe7b)_](https://github.com/adamsrnmsu/ferrofire/commit/41ffe7b585a529146706d965a4427ed4f3f5aaf5)

- design a HELICS federate for ferrofire run [_(e53e2c0)_](https://github.com/adamsrnmsu/ferrofire/commit/e53e2c08bc9fd0a3f2db303e114b82102f736189)

- design for IEC 104 and BACnet clients (ww-sh4) [_(bd082bf)_](https://github.com/adamsrnmsu/ferrofire/commit/bd082bfe6ee1b279c269db3cd6c05a8a38e1ac79)

- _(fd)_ clients page, fuzz targets, plan rows 7-9 built [_(643d77b)_](https://github.com/adamsrnmsu/ferrofire/commit/643d77ba367100fd38707398b2803e39d626c5c8)

- implementation plan for the Modbus client and DNP3 master (ww-7mw.1) [_(267c3d1)_](https://github.com/adamsrnmsu/ferrofire/commit/267c3d11ff4ca1b0dfa7bf1cfed038c0a3c63175)

- design for the Modbus client and DNP3 master, bennu and FEP modes (ww-7mw.1) [_(95609e2)_](https://github.com/adamsrnmsu/ferrofire/commit/95609e2ca93ef8f8b3cc5eecf296073c48322d8b)

- _(testing)_ scoped mutation result of the SCPI controller (ww-pf4) [_(163febe)_](https://github.com/adamsrnmsu/ferrofire/commit/163febe29730f740530744014f0378061f0e23fd)

- _(testing)_ one SCPI section again (ww-27o) [_(eca12de)_](https://github.com/adamsrnmsu/ferrofire/commit/eca12de604fd9dbbc4d91fd4028302515e6da4ec)

- _(scpi)_ the <scpi-client> section, and the spec brought in line with what was built (ww-otj.88) [_(34dd008)_](https://github.com/adamsrnmsu/ferrofire/commit/34dd008bd373bdeb4738d83fa3380f8b53f87411)

- _(scpi)_ <scpi-client> design spec (ww-otj.88) [_(e66f3df)_](https://github.com/adamsrnmsu/ferrofire/commit/e66f3dff67bf2dc56f02d36bd14636c660631d13)

- _(bench)_ bennu field-device ACK hold results (ww-ieb) [_(eee1352)_](https://github.com/adamsrnmsu/ferrofire/commit/eee1352989fcf3f6ba79966ad06b8affde4e47bc)

### 🧪 Testing

- _(siren)_ run bennu's unchanged Siren against ferrofire (make siren-check) [_(c8998df)_](https://github.com/adamsrnmsu/ferrofire/commit/c8998dfe2514d11dbfeb1a07a7a9ef0eca064109) ([PR 14](https://github.com/adamsrnmsu/ferrofire/pull/14))

- _(fd/modbus)_ pin that a negative scaled value reads 0 as on stock (ww-4d7) [_(c17127c)_](https://github.com/adamsrnmsu/ferrofire/commit/c17127ce3c2e2d1ffe7002846905f9b7382aded9)

- _(conformance)_ serial line model in the pty relay: port settings, pacing at the line speed, mismatch, negative runs (ww-y51) [_(275564b)_](https://github.com/adamsrnmsu/ferrofire/commit/275564b782a1d6afb66d224aad24369daa32aa38)

- _(conformance)_ stock-over-pty runs for the Modbus and DNP3 servers and clients (ww-8k4) [_(6e7e246)_](https://github.com/adamsrnmsu/ferrofire/commit/6e7e246bddd1aeea9c96d00c690babd5e9329901)

- _(fuzz)_ command-interface target; docs: what the fep echo rule cannot see [_(4778a5c)_](https://github.com/adamsrnmsu/ferrofire/commit/4778a5cbcb8d2df8c3a375fffca361e1e1e59e06)

- _(conformance)_ stock fd-client goldens for Modbus and DNP3 [_(fc51177)_](https://github.com/adamsrnmsu/ferrofire/commit/fc511776bed530793bd3954478c30f47c242b0fe)

- _(scpi)_ a client logs each outage once, also the one after a connection (ww-pf4) [_(c9e1eb5)_](https://github.com/adamsrnmsu/ferrofire/commit/c9e1eb5dbe29a0d857766b44658b60275a51d609)

- _(scpi)_ <scpi-client> follows an instrument we did not write, scpi-parser (ww-27o) [_(6b59c6f)_](https://github.com/adamsrnmsu/ferrofire/commit/6b59c6faeca6ac6e1e4bcd9e92b1a12ab00b2cfa)

- _(scpi)_ a controller drives a ferrofire instrument over VXI-11 through its portmapper (ww-27o) [_(fed93d6)_](https://github.com/adamsrnmsu/ferrofire/commit/fed93d6835dbbd91c5891c58691c58aac26058a2)

- _(scpi)_ the reconnect pause is 1 s again after a connection that worked (ww-pf4) [_(06e3da6)_](https://github.com/adamsrnmsu/ferrofire/commit/06e3da6428ae30a44ea82feb008ffb59ec5e42f5)

- _(scpi)_ a client whose instrument stays away logs one line and stops promptly (ww-otj.88) [_(224ee1b)_](https://github.com/adamsrnmsu/ferrofire/commit/224ee1bf312ffa2e42c3cc6eaad2f43886121e9e)

- _(scpi)_ a ferrofire controller drives a ferrofire instrument over raw socket and HiSLIP (ww-otj.88) [_(5a6f3c1)_](https://github.com/adamsrnmsu/ferrofire/commit/5a6f3c13c8c4d45ac39dad1d2af4c57e5510dac2)

### ⚙️ Miscellaneous Tasks

- PLATFORM=linux/amd64 ./build-linux.sh makes a real x86-64 binary [_(a23bb93)_](https://github.com/adamsrnmsu/ferrofire/commit/a23bb935cefbdddf8c1fe07ce340413ccd632236)

- _(conformance)_ ffc-stock-2026.11.03:22.04 on Docker Desktop is the stock oracle [_(cff7d33)_](https://github.com/adamsrnmsu/ferrofire/commit/cff7d33ef7094383c836bc2e4a996752e03e1bb9)

# [2026.11.15](https://github.com/adamsrnmsu/ferrofire/compare/v0.1.1...v2026.11.15) - 2026-11-15

### 🚀 Features

- _(bench)_ STOCK_IMAGE / STOCK_VERSION selector and a build recipe for the v2026.11.03 stock image (ww-1df.47) [_(beeda84)_](https://github.com/adamsrnmsu/ferrofire/commit/beeda847dcb0b87106f1e22f93e8294cc4547aab)

- _(image)_ seed and supervise the RTU firmware from the data partition [_(3d10832)_](https://github.com/adamsrnmsu/ferrofire/commit/3d108328fb28fd3061c7602c62b98e4b9d9cc631)

- _(image)_ Buildroot arm64 RTU base with read-only root and data partition [_(300bc43)_](https://github.com/adamsrnmsu/ferrofire/commit/300bc43d31625c2d04faed5ee21494afd4d96315)

- _(watch)_ supervise the field device from a pushable firmware file [_(c546ea7)_](https://github.com/adamsrnmsu/ferrofire/commit/c546ea78b544e50f55be00df8b7d3a74ce061433)

- _(bench)_ control-latency subset on the live range, 1/2/5 RTUs, ferrofire and stock bennu, 3 reps, raw CSV (ww-1df.23.5) [_(7c9fa8f)_](https://github.com/adamsrnmsu/ferrofire/commit/7c9fa8f22d031a783aff5d2fbb9e0df0d76b369b)

- _(bench)_ live-range runner for the control-latency subset (provider VM + up to 5 RTU VMs through minimega cc) (ww-1df.23.5) [_(80fe0fb)_](https://github.com/adamsrnmsu/ferrofire/commit/80fe0fb4567498eccf4f0d20df0704a763f77a24)

- _(bench)_ stock bennu baseline of the control-latency matrix, raw CSV and summary (ww-1df.23.4) [_(9febe26)_](https://github.com/adamsrnmsu/ferrofire/commit/9febe26f1e5abab98f45f928fc7a17817e8a7c85)

- _(bench)_ stock bennu stack for the control-latency bench (pybennu PyPower + bennu-field-deviced), one fresh stack per cell (ww-1df.23.4) [_(812b4b8)_](https://github.com/adamsrnmsu/ferrofire/commit/812b4b8098bdb07f7b753c8100414a2626b7010d)

- _(bench)_ control-latency matrix on ferrofire, raw CSV per run (ww-1df.23.3) [_(0d4d4b0)_](https://github.com/adamsrnmsu/ferrofire/commit/0d4d4b0bd6af42418b5347a8cd6e2ef20875b3e0)

- _(bench)_ SCADA driver and docker harness for the control-latency bench (ww-1df.23.3) [_(1f52a75)_](https://github.com/adamsrnmsu/ferrofire/commit/1f52a75bf21cb5733bff1c02f505ac44dcb2c27d)

- _(run)_ --stamp-writes logs when each accepted write was applied and solved (ww-1df.23.3) [_(f33a7b9)_](https://github.com/adamsrnmsu/ferrofire/commit/f33a7b9c1d7344299401e39e57e103496634e64d)

- _(power)_ generator ramp on spin-up and spin-down, with ramp state and target tags (ww-1df.23.2) [_(44bb4c7)_](https://github.com/adamsrnmsu/ferrofire/commit/44bb4c76117c15f4642c1e6cd91512cfbd1b366c)

- _(bench)_ synthetic 1250-breaker grid generator for the control-latency bench [_(a7ee2ae)_](https://github.com/adamsrnmsu/ferrofire/commit/a7ee2ae4498460fb8e86536065da58086ba5c516)

- _(provider)_ Q-limit enforcement loop and a ground-truth HTTP page (ww-1df.2, ww-1df.3) [_(fbea626)_](https://github.com/adamsrnmsu/ferrofire/commit/fbea6265b09deb5ce9e0e4336ed5b1c2ea3d3a19)

- _(scpi)_ ferrofire scpi speaks HiSLIP and VXI-11 and finds a rejected query at once under --check (ww-otj.85) [_(f7135cf)_](https://github.com/adamsrnmsu/ferrofire/commit/f7135cf5e8c482e6dac0ed4e1545e2a72093cd4a)

- _(scpi)_ shared status scope, *RST defaults, bare CR, number errors; HiSLIP and VXI-11 servers (ww-otj.85) [_(b59caf4)_](https://github.com/adamsrnmsu/ferrofire/commit/b59caf415468d1b2107e5f21d289660072369d23)

- _(iccp)_ answer the ACSE release after Conclude, Zeek weirds, s7comm coexistence, Supported_Features block names [_(3847d41)_](https://github.com/adamsrnmsu/ferrofire/commit/3847d412dd3ce4531246a651136df49531614946)

- _(iccp)_ preset data sets and transfer sets per partner row (ww-otj.71) [_(35ae0e2)_](https://github.com/adamsrnmsu/ferrofire/commit/35ae0e2eca3e384645069df5e919f4bb86b2d439)

- _(elastic)_ ferrofire groundtruth and the provider's Elasticsearch/OpenSearch export [_(791a3cf)_](https://github.com/adamsrnmsu/ferrofire/commit/791a3cfbb5979a146abc00d55b355f69088972f9)

### 🐛 Bug Fixes

- _(datagram)_ accept a body without the trailing NUL (ww-y87) [_(77494f0)_](https://github.com/adamsrnmsu/ferrofire/commit/77494f020655519a6c56449fcf60b17dcd7762ae)

- _(fd)_ grow the input SO_RCVBUF and drain the socket before parsing (ww-c2i) [_(416ced8)_](https://github.com/adamsrnmsu/ferrofire/commit/416ced87315df4b24fab6ea0abcfaa59db53dc13)

- _(image,watch)_ no su to root over the network; signal the firmware process group [_(248a48c)_](https://github.com/adamsrnmsu/ferrofire/commit/248a48c6c38aa1934bb209954033dbe5f739f756)

- _(bench)_ field-device microbench drop test, redo the M and L Modbus runs (ww-1df.41) [_(bf99841)_](https://github.com/adamsrnmsu/ferrofire/commit/bf998418e5da4bdc304d445197a8ad7be6dbd741)

- _(image)_ boot as a phenix drop-in: miniccc path, e1000, no dummy link [_(6c3ca21)_](https://github.com/adamsrnmsu/ferrofire/commit/6c3ca21e343556fbf68dd427014bf88e81b09ffd)

- _(fd)_ hold a provider-ACKed point against stale stream values [_(fd307c6)_](https://github.com/adamsrnmsu/ferrofire/commit/fd307c6852e69df38a1a56e11943c17d969cb083)

- _(transport)_ RADIO publisher picks a multicast interface for `*` and rides out EAGAIN [_(2ed4359)_](https://github.com/adamsrnmsu/ferrofire/commit/2ed4359193ef581ed50a985fc6d01acdf4b21ff0)

- _(scpi)_ the UDP portmapper never answers a message that is not a CALL [_(8120e63)_](https://github.com/adamsrnmsu/ferrofire/commit/8120e636c99d3b49da7b5196254ef5b7c3e23a54)

- _(scpi)_ a HiSLIP session waiting for the lock ends when its client leaves [_(3ae64ae)_](https://github.com/adamsrnmsu/ferrofire/commit/3ae64ae68f109fda39ffecd35eeb73498b51e048)

- _(iccp)_ field-shaped DSTransferSet, Transfer_Set_Name and data sets (ww-otj.64, ww-otj.65) [_(72958a1)_](https://github.com/adamsrnmsu/ferrofire/commit/72958a1b64536571bde1b5ee50c94a871c7de3c6)

### 🚜 Refactor

- _(scpi)_ split the RPC call, the core dispatch, the client run, HiSLIP recv and VXI-11 open under the CRAP limit (ww-otj.85) [_(a065160)_](https://github.com/adamsrnmsu/ferrofire/commit/a065160194e1511d64817692af4547eefd52a6ed)

### ⚡ Performance

- _(iccp)_ cheaper ReadSet path, one store lookup per member, no member-list clone (ww-1df.52) [_(158282e)_](https://github.com/adamsrnmsu/ferrofire/commit/158282eda645abe2bb50c9491a50df2bf35e4e8f)

- _(bennu)_ reuse the engine's snapshot and message buffers across ticks (ww-1df.51) [_(0c76e68)_](https://github.com/adamsrnmsu/ferrofire/commit/0c76e689718a9a5a6f3c7d7e33c83ca47c633df3)

- _(fd)_ drop needless borrows at EventLog::log call sites (ww-1df.50) [_(b10c23d)_](https://github.com/adamsrnmsu/ferrofire/commit/b10c23d2390a65b46ef5154aa928f116eb61dee0)

- _(fd)_ EventLog::log skips stamp and formatting when the log has nowhere to write (ww-1df.50) [_(0dec7b7)_](https://github.com/adamsrnmsu/ferrofire/commit/0dec7b7c70c4215e54d1b2d77a1897be69d694c6)

- _(power)_ sparse LU for the power flow (ww-1df.49) [_(f9da794)_](https://github.com/adamsrnmsu/ferrofire/commit/f9da79471e2faa6efc26cafac9e349745c23b0ae)

- _(model)_ skip the evals that cannot change a value (ww-1df.39) [_(b4bb8c8)_](https://github.com/adamsrnmsu/ferrofire/commit/b4bb8c884e9fd7ae14f4e2cc79a68e4b5e1d2481)

- _(bennu)_ resolve slice positions once and write publish messages in place (ww-1df.38) [_(d88fdbf)_](https://github.com/adamsrnmsu/ferrofire/commit/d88fdbf997a81bea14ad6bf75725e028a083254f)

- _(model)_ sync the power state once per write batch (ww-1df.37) [_(2cc5b75)_](https://github.com/adamsrnmsu/ferrofire/commit/2cc5b755a4797289ab88d04096c8de3d4288b634)

- _(bennu)_ build the QUERY reply once in Meta (ww-1df.36) [_(0add760)_](https://github.com/adamsrnmsu/ferrofire/commit/0add760e8962d0e71bff87961df58b1b13210b77)

### 📚 Documentation

- _(profiling)_ ICCP read path independently re-measured (ww-1df.52) [_(7106c85)_](https://github.com/adamsrnmsu/ferrofire/commit/7106c8580b1a4e3e4a27d529395e5b876b422ea9)

- _(profiling)_ snapshot-buffer reuse independently re-measured (ww-1df.51) [_(0fe5002)_](https://github.com/adamsrnmsu/ferrofire/commit/0fe5002a721b720132fe0b0dfc4dbe7f9e708ba2)

- _(profiling)_ EventLog disabled path independently re-measured (ww-1df.50) [_(22ea068)_](https://github.com/adamsrnmsu/ferrofire/commit/22ea068c4d7f632f3e3634f3cb0304033601648f)

- _(profiling)_ EventLog disabled-path measurement (ww-1df.50) [_(8417461)_](https://github.com/adamsrnmsu/ferrofire/commit/84174611b9b8dff2499a144d910671cf2b461c56)

- _(profiling)_ sparse LU independently re-measured (ww-1df.49) [_(bd108eb)_](https://github.com/adamsrnmsu/ferrofire/commit/bd108ebf6b00a504efd62c9872dc00b2d990d284)

- _(profiling)_ sparse LU measured and kept (ww-1df.49) [_(653e846)_](https://github.com/adamsrnmsu/ferrofire/commit/653e846f0a965ab05787f82c8811abb3d15119c2)

- _(bench)_ maximum publish rate, ferrofire to ferrofire (ww-1df.43) [_(aa66b75)_](https://github.com/adamsrnmsu/ferrofire/commit/aa66b752c25ed99ab729bcd3bbae15cea4d14565)

- _(bench)_ the fixed field device rerun and the 2x2 cell completed (ww-c2i, ww-y87) [_(1cc016c)_](https://github.com/adamsrnmsu/ferrofire/commit/1cc016c98eb5d614b0a335d52d50183cc2074f31)

- _(bench)_ rerun stock side with bennu v2026.11.03 (ww-1df.47) [_(f12d187)_](https://github.com/adamsrnmsu/ferrofire/commit/f12d187e4b80f874074b88b8444e36fb0c5b74c9)

- _(findings)_ review fixes [_(a1b8c8e)_](https://github.com/adamsrnmsu/ferrofire/commit/a1b8c8efb5f1279d005a4dcdeb922fb49b1ea680)

- _(findings)_ final cross, field-device and C++ provider results [_(d62a594)_](https://github.com/adamsrnmsu/ferrofire/commit/d62a5941411f08a8de233e87d94fe034bdefaa85)

- fix report numbers that did not match the raw data (ww-1df.45) [_(b549fa9)_](https://github.com/adamsrnmsu/ferrofire/commit/b549fa9d2210bb7b20509345f5b01c69f0a87015)

- _(bench)_ cross, fdmicro and cppprov report corrections [_(c51a1ce)_](https://github.com/adamsrnmsu/ferrofire/commit/c51a1ceb304e0cd60d45f1d0712e12cd14f5bfd1)

- _(bench)_ ferrofire vs bennu-simulink-provider with a stub model (ww-1df.42) [_(8f1f06a)_](https://github.com/adamsrnmsu/ferrofire/commit/8f1f06a6788c63672be8894d9b4911dbbd02be5e)

- _(bench)_ field-device microbench, ferrofire vs stock bennu (ww-1df.41) [_(80b466b)_](https://github.com/adamsrnmsu/ferrofire/commit/80b466bd210ac04433ae2fa604f83a1564f24125)

- _(bench)_ 2x2 provider x field-device cross bench (ww-1df.40) [_(e1ed566)_](https://github.com/adamsrnmsu/ferrofire/commit/e1ed566245d5c68bedb1b8336f0c55bb1c5e6a37)

- _(findings)_ review fixes [_(aa03eea)_](https://github.com/adamsrnmsu/ferrofire/commit/aa03eeac76f367fcac74f4757335e4b3bd7cc422)

- _(findings)_ one-page chart-led summary of the benchmark and test results [_(a233a39)_](https://github.com/adamsrnmsu/ferrofire/commit/a233a3947d3ca715550ee59e1ce1a06c09417147)

- design and plan for the ferrofire RTU image (shared base + variant 1) [_(646e4c9)_](https://github.com/adamsrnmsu/ferrofire/commit/646e4c93e31311c52abdfbec21c050d1b7a88fec)

- _(bench)_ stock bennu at faster publish intervals (ww-1df.35) [_(ad478ad)_](https://github.com/adamsrnmsu/ferrofire/commit/ad478ad2f1e0e97b9a66f8bda6cbbc0b1cce1756)

- _(profiling)_ where the provider and field-device CPU goes, six measured optimizations (ww-1df.34) [_(9ad6d5e)_](https://github.com/adamsrnmsu/ferrofire/commit/9ad6d5edb2966dfe3e61f862840f21cb420fcad7)

- _(bench)_ split order violations into real reorders and same-publish chunk skew (ww-1df.33) [_(afe1b2d)_](https://github.com/adamsrnmsu/ferrofire/commit/afe1b2dd346105aaf238e1b05d804abc42c2ef9f)

- _(bench)_ re-run the ferrofire control-latency bench after the ACK hold (ww-1df.32) [_(29daf86)_](https://github.com/adamsrnmsu/ferrofire/commit/29daf86bc0705655647a06f4422a95e6b5f5aa4b)

- _(bench)_ control-latency report with charts, ferrofire vs stock bennu, Docker vs range, and a results.md section (ww-1df.23.6) [_(3a59b48)_](https://github.com/adamsrnmsu/ferrofire/commit/3a59b48d03066b9b78c54d424333fbdb4867fa29)

- _(testing)_ fuzz runs of the HiSLIP and VXI-11 targets (ww-otj.85) [_(8a079c0)_](https://github.com/adamsrnmsu/ferrofire/commit/8a079c02b19aa9b2862577e7ab9a8367198ea8aa)

- _(testing)_ SCPI mutation result (ww-otj.85) [_(4d557bf)_](https://github.com/adamsrnmsu/ferrofire/commit/4d557bf89aa10cac560d7e25a7dd473894d2162d)

### 🎨 Styling

- _(mms)_ put the LINGER constant before the POLL doc comment it split [_(6440107)_](https://github.com/adamsrnmsu/ferrofire/commit/6440107f50ddd2b5c095881b2f98b6906afd574d)

### 🧪 Testing

- _(iccp)_ pin the bytes of a ReadSet and a Read answer (ww-1df.52) [_(44296cf)_](https://github.com/adamsrnmsu/ferrofire/commit/44296cf85d467009cd4a0d8606f2f7defa51e39f)

- _(bennu)_ cover a same-length stale snapshot start (ww-1df.51) [_(f30b2be)_](https://github.com/adamsrnmsu/ferrofire/commit/f30b2be5cb06c85a024a0113c2f1643791460b3a)

- _(datagram)_ half, cut-in-value, trailing-garbage and mid-NUL bodies are still refused or harmless (ww-y87) [_(5cbed31)_](https://github.com/adamsrnmsu/ferrofire/commit/5cbed31ce1737afe5e73b098dcd573c98e77bd83)

- _(watch)_ give waits_for_stable_firmware a poll well above its write gap (ww-jqo) [_(829ad54)_](https://github.com/adamsrnmsu/ferrofire/commit/829ad5438cff101b6709a5c2e74acfb599f96d05)

- _(scpi)_ a for loop for the scripted peer's replies (clippy) (ww-otj.85) [_(e3edfbd)_](https://github.com/adamsrnmsu/ferrofire/commit/e3edfbd42e0127e5c1ea302919dc6e24ba087741)

- _(scpi)_ an empty raw-socket response line is a response (ww-otj.85) [_(1c5dea4)_](https://github.com/adamsrnmsu/ferrofire/commit/1c5dea47571b82ab7543dd50c86fa07855c19537)

- _(scpi)_ the client handshakes against a scripted HiSLIP and VXI-11 peer; pin the remaining boundaries (ww-otj.85) [_(1c22dd2)_](https://github.com/adamsrnmsu/ferrofire/commit/1c22dd2cb253dac9f9b884055ba0f4c529d13d65)

- _(scpi)_ pin the HiSLIP pending-response limit at its boundary (ww-otj.85) [_(24fb50a)_](https://github.com/adamsrnmsu/ferrofire/commit/24fb50af5f48a6b01c7f1eacd86ebeb1b03c34ed)

- _(scpi)_ ports without a probe socket, waits where a second connection must see the first's effect (ww-otj.85) [_(465fc1e)_](https://github.com/adamsrnmsu/ferrofire/commit/465fc1ed05ed0698f9586338e57fad22ed47a011)

- _(scpi)_ unit tests for the HiSLIP and VXI-11 client wires over a scripted stream; test ports below the ephemeral range (ww-otj.85) [_(105377a)_](https://github.com/adamsrnmsu/ferrofire/commit/105377a0b9c0cd8debd40c06a688ca2b38231686)

- _(scpi)_ never hand two tests of a process the same free port (ww-otj.85) [_(a959d63)_](https://github.com/adamsrnmsu/ferrofire/commit/a959d6373374a3e0dca8fac89d776489c1b0a934)

- _(scpi)_ kill the mutation survivors in the pure parts (ww-otj.85) [_(a10250e)_](https://github.com/adamsrnmsu/ferrofire/commit/a10250e714d245ddd2e2e41e51cfdad1c38bc40f)

- _(scpi)_ HiSLIP and VXI-11 transcript goldens (ww-otj.85) [_(33ee29c)_](https://github.com/adamsrnmsu/ferrofire/commit/33ee29c251ad926efe459c503c27f8d30b9ca328)

- _(scpi)_ conformance covers lxi discover; clear the queue before the garbage section (ww-otj.85) [_(d0b045f)_](https://github.com/adamsrnmsu/ferrofire/commit/d0b045f6dcde459e243956f4db17fa4fe44d0a62)

- _(scpi)_ fuzz targets for HiSLIP and the RPC/XDR decoder, conformance with PyVISA over HiSLIP and VXI-11, lxi without --raw; docs (ww-otj.85) [_(bfb3a6b)_](https://github.com/adamsrnmsu/ferrofire/commit/bfb3a6bf1cccda4a02c93e29ca997ac4829c27e8)

- _(scpi)_ HiSLIP and VXI-11 socket tests (ww-otj.85) [_(6491093)_](https://github.com/adamsrnmsu/ferrofire/commit/64910931bd4c5c966ab63b9112e0cbf89f88e60e)

- _(iccp)_ tolerate the one known indefinite-length weird on the real iccp capture (ww-otj.84) [_(f37b1bd)_](https://github.com/adamsrnmsu/ferrofire/commit/f37b1bdb8868be3aef8ee12470266216a3d5fb3d)

### ⏩ CI/CD

- _(release)_ CalVer versions (vYYYY.M.D) like sceptre-bennu (ww-1df.30) [_(27c0e0a)_](https://github.com/adamsrnmsu/ferrofire/commit/27c0e0a150d7812cc2926a0c453c335cdefce81a)

- ship glibc 2.17 (gnu) release binaries next to musl [_(b337d85)_](https://github.com/adamsrnmsu/ferrofire/commit/b337d85f6ec3d31d5a5281c8eb1e80480eabf354)

# [0.1.1](https://github.com/adamsrnmsu/ferrofire/compare/v0.1.0...v0.1.1) - 2026-11-11

### 🐛 Bug Fixes

- _(release)_ inline the zig pins so a tag-dispatched rebuild works on old tags [_(6d83ccb)_](https://github.com/adamsrnmsu/ferrofire/commit/6d83ccbcac40c9c3cd861b01feb9eb82e98cdf80)

- _(release)_ build musl binaries with zig instead of apt; apt mirror fallback in the CI image [_(6f6a53e)_](https://github.com/adamsrnmsu/ferrofire/commit/6f6a53e2a2fe134574cfa036d5504f923a17fe2c)

### 🚜 Refactor

- _(scpi)_ read analog tags with MEASure:SCALar instead of ANALog [_(77e3da6)_](https://github.com/adamsrnmsu/ferrofire/commit/77e3da60b2c95cffc654ee95998f1614defc505b)

# [0.1.0](https://github.com/adamsrnmsu/ferrofire/releases/tag/v0.1.0) - 2026-11-11

### 🚀 Features

- _(cli)_ ferrofire scpi, a client for SCPI instruments [_(7c283b3)_](https://github.com/adamsrnmsu/ferrofire/commit/7c283b3d5d0cd238341b079af9c146b5c38bf54c)

- _(fd)_ SCPI instrument server (<scpi-server>, proto-scpi) [_(772a526)_](https://github.com/adamsrnmsu/ferrofire/commit/772a5261cf6f85746c1dd9da9e0d581c9845118d)

- _(scpi)_ program message syntax (units, headers, parameters) shared by server and client [_(4169f5b)_](https://github.com/adamsrnmsu/ferrofire/commit/4169f5b202321f52db7c1fa7a87ed5f4e518ddfc)

- _(fd)_ fd_mqtt fuzz target; clippy fixes (ww-otj.56) [_(efd9854)_](https://github.com/adamsrnmsu/ferrofire/commit/efd985472d7ed5da2588dce6e88f2d9c9d204b5d)

- _(fd)_ <mqtt-client> session, config and Mosquitto integration tests (ww-otj.56) [_(40bdba6)_](https://github.com/adamsrnmsu/ferrofire/commit/40bdba64f8bb300864b0dca7ca74f52f63900a92)

- _(fd)_ MQTT client engine and Sparkplug B payloads (proto-mqtt, ww-otj.56) [_(8f28e39)_](https://github.com/adamsrnmsu/ferrofire/commit/8f28e39e6729bcf0b2e815abc19c54df0af63951)

- _(fd)_ Modbus/TCP server (<modbus-server>), byte-equal to stock bennu (ww-otj.57) [_(09f2e8c)_](https://github.com/adamsrnmsu/ferrofire/commit/09f2e8c8943ebf6ee0d3c35d140595b82fff4301)

- _(iccp)_ TASE.2 server on the shared MMS layer, with a thin test client (ww-otj.46) [_(2b38a01)_](https://github.com/adamsrnmsu/ferrofire/commit/2b38a01f08624ef875cf06a4742491b7011c562f)

- _(iec61850)_ MMS server and GOOSE publisher from the point map, on a reusable MMS layer (ww-otj.45) [_(d4a820f)_](https://github.com/adamsrnmsu/ferrofire/commit/d4a820fcf31d30e30f8db765586e377cce11b17d)

- _(top)_ ferrofire top, a live ratatui view of tag values, age and staleness with a log pane (ww-otj.39) [_(6e1e49b)_](https://github.com/adamsrnmsu/ferrofire/commit/6e1e49b47c1626623ec65588b9992daec2556a8c)

- _(doctor)_ ferrofire doctor checks provider REP, multicast arrival, group id, seq gaps, bystander flood, clock skew and stale tags with a fix per failure (ww-otj.27) [_(8670715)_](https://github.com/adamsrnmsu/ferrofire/commit/8670715d193487863c92a934548ba723e6217599)

- _(explain)_ ferrofire explain MODEL TAG prints kind, expression, inputs, units, limits offline (ww-otj.29) [_(869d26a)_](https://github.com/adamsrnmsu/ferrofire/commit/869d26a5181192d09684474198aa5fc59922de4d)

- _(probe)_ diff compares RTU Modbus values with the provider over one persistent connection per RTU (ww-otj.28) [_(f1250e7)_](https://github.com/adamsrnmsu/ferrofire/commit/f1250e7296460bd876ec7810ea7e2540b7a8eded)

- _(probe)_ record writes the published values to CSV, one row per cycle with stale flags (ww-otj.26) [_(2f6f44d)_](https://github.com/adamsrnmsu/ferrofire/commit/2f6f44d67d2cf75d9a4ddfeea3202e964a3e7b3e)

- _(probe)_ play runs a script of timed writes (ww-otj.25) [_(62be869)_](https://github.com/adamsrnmsu/ferrofire/commit/62be869199f15d618c4db61aa32926f776c9a450)

- _(probe)_ write type/limit checks (--model), --dry-run; provider rejects out-of-range with ERR naming the limit (ww-otj.24) [_(99493ad)_](https://github.com/adamsrnmsu/ferrofire/commit/99493ad6f56b25135577c3bc8b4c20ff053b8dde)

- _(dnp3)_ outstation module, differential-tested against stock bennu (ww-otj.44) [_(48391da)_](https://github.com/adamsrnmsu/ferrofire/commit/48391dadf403b316a8bfb34645ebaf1a34d157aa)

- _(probe)_ tag globs for read/write/watch expanded against QUERY; tag completion from cached QUERY (ww-otj.23) [_(8e3fe96)_](https://github.com/adamsrnmsu/ferrofire/commit/8e3fe968ba78fafe7f327a086d2b6a47dfa72b79)

- _(probe)_ ferrofire probe query|read|write|watch with --json, write audit line, watch age/stale/seq gaps (ww-otj.21) [_(38e006f)_](https://github.com/adamsrnmsu/ferrofire/commit/38e006f6e5e5961c868d5aec01022d399c3bb2ce)

- _(transport)_ pure-Rust zeromq crate replaces libzmq for REQ/REP; libzmq only a dev-dependency (ww-otj.34) [_(557e3f4)_](https://github.com/adamsrnmsu/ferrofire/commit/557e3f4ae2d1920c8d4d504d7e9a4f9c45d53d90)

- _(conformance)_ testpeers image and acceptance harness, proven on stock bennu DNP3 (ww-otj.43) [_(1aff767)_](https://github.com/adamsrnmsu/ferrofire/commit/1aff767e19270255febcb160fc59c6fc88e525d0)

- _(log)_ ferrofire log status|on|off|level|tail on a running process, idempotent, prints destination (ww-otj.30) [_(c2e1e31)_](https://github.com/adamsrnmsu/ferrofire/commit/c2e1e31b57c98eddf63da9fe40d7dd4c26d5d738)

- _(iccp)_ Zeek (Spicy) analyzer and Wireshark post-dissector for ICCP/TASE.2 (ww-otj.49) [_(548573d)_](https://github.com/adamsrnmsu/ferrofire/commit/548573df804983d5daea2f62701b76673cadd21a)

- _(fd)_ field-device core: config loader, datastore, logic, provider link, module registry (ww-otj.42) [_(1b03809)_](https://github.com/adamsrnmsu/ferrofire/commit/1b03809c5fac7c70b57c56707a15581f9c6cc8d9)

- _(log)_ tracing + tracing-subscriber with a reload level and switchable output (ww-otj.33) [_(98843b5)_](https://github.com/adamsrnmsu/ferrofire/commit/98843b5382896cc8716548843c81241507c70b2d)

- _(cli)_ clap derive CLI for every subcommand, ferrofire completions <shell> (ww-otj.32) [_(bb8746f)_](https://github.com/adamsrnmsu/ferrofire/commit/bb8746f86539cb5670e55d47dcf54ef4fe10cb4b)

- _(datagram)_ per-tag age and Stale quality in Receiver (ww-otj.22) [_(3575058)_](https://github.com/adamsrnmsu/ferrofire/commit/35750588a6d3c08cbc7df0f38bafc3e30e12465a)

- _(bench)_ live waterway-arm64 range runs for datagram v1 (1 h, per-RTU, snooping, faults, pull matrix) (ww-otj.19, ww-2s0) [_(08bf1a3)_](https://github.com/adamsrnmsu/ferrofire/commit/08bf1a33ef120b1e45916398f3ac91b080dd8f3c)

- _(bench)_ datagram v1 client, matrix runner, report and 117-run results (ww-otj.18) [_(aa94617)_](https://github.com/adamsrnmsu/ferrofire/commit/aa94617b58f9adbd8fddb90024d834cc0665ca13)

- _(robust)_ every request gets one reply, softer startup errors, non-blocking UDP, datagram receiver (ww-otj.20) [_(b946592)_](https://github.com/adamsrnmsu/ferrofire/commit/b9465927927aaff06c5f8b39c52b7dfa703aab02)

- _(bench)_ pull-bridge mode (N RTUs x K tags), results and docs (ww-otj.11) [_(7466bcd)_](https://github.com/adamsrnmsu/ferrofire/commit/7466bcd8bcb04eb5bbff947d9446d36c7c5e5191)

- batched READ and pull-bridge subcommand (ww-otj.11) [_(0ae12a8)_](https://github.com/adamsrnmsu/ferrofire/commit/0ae12a87c0bedc2c1cf1d1703034db1e3d456c6b)

- _(bench)_ zmq vs nng benchmark harness (client, packet monitor, orchestrator) [_(705440a)_](https://github.com/adamsrnmsu/ferrofire/commit/705440abc2617b34e5b34431a30502ae7dfa1576)

- deploy recipe for the nng-only image, build-overlay checks the variant [_(53d813c)_](https://github.com/adamsrnmsu/ferrofire/commit/53d813c94e1ec27073d9d7d53192f8b9b22680ea)

- selectable transport, zmq or nng, behind a Transport trait [_(8dad3d0)_](https://github.com/adamsrnmsu/ferrofire/commit/8dad3d004435c97a74ee876480b7412ade5cb129)

### 🐛 Bug Fixes

- _(mms)_ parameterCBB is negotiated down; ferrofire-level nesting/CBB test; fuzz crate carries the patch (ww-otj.61) [_(613885a)_](https://github.com/adamsrnmsu/ferrofire/commit/613885a2c440a9df0e534ab7535dfe2b85724b8f)

- _(mqtt)_ bounded queue cannot livelock, retained commands ignored, NCMD at QoS 1, birth timestamps (ww-otj.56) [_(517475b)_](https://github.com/adamsrnmsu/ferrofire/commit/517475b41f86c2fac2bb9612e2fdbc3e94354651)

- _(parsers)_ a refused read of Supported_Features/TASE2_Version teaches nothing; Zeek log limits (ww-otj.67) [_(996fc87)_](https://github.com/adamsrnmsu/ferrofire/commit/996fc87f20e681565c899178fa1a89fdfea8519e)

- _(iccp)_ 12-bit Supported_Features, TASE2_Version 2000.8 (configurable), calling AP-title in the thin client (ww-otj.62, .63, .66) [_(1b952ac)_](https://github.com/adamsrnmsu/ferrofire/commit/1b952ac59a8ca5518819dae70520808793fe3997)

- _(mms)_ Initiate nesting never above the proposal, object-non-existent is ServiceError access 2 (ww-otj.61) [_(8aa0cdb)_](https://github.com/adamsrnmsu/ferrofire/commit/8aa0cdb0e043da4cac2782404777883fa2e3ca60)

- _(charts)_ 05a y-axis clipped the 22.0 dot; 05b slow-mode range 144-162; 06b note said 10 ms, data says up to 1.4 ms [_(c40c72d)_](https://github.com/adamsrnmsu/ferrofire/commit/c40c72d2efd743f13f2565b16ed2b304f9f44a5e)

- _(log)_ the client times out on a silent process instead of hanging; waterway.yaml comment matches the provider's boolean check [_(a6d5675)_](https://github.com/adamsrnmsu/ferrofire/commit/a6d56751530b189de51843a148a3ca0777a0303e)

- _(iec61850)_ close sockets that never finish the handshake; send a GOOSE state change at once and tick at 1 ms so T1 retransmits are not lumped (ww-otj.45) [_(673093f)_](https://github.com/adamsrnmsu/ferrofire/commit/673093ff74b50c93cbed48b48f62465547d7d0db)

- _(probe)_ play rejects an at: beyond 1e9 s instead of panicking in Duration arithmetic [_(fc0dbae)_](https://github.com/adamsrnmsu/ferrofire/commit/fc0dbaed21012cf1460520accf04f1b38b22cbd2)

- _(datagram)_ receiver tolerates reordered chunks (seq window, per-tag newest cycle) (ww-d4a) [_(1f02594)_](https://github.com/adamsrnmsu/ferrofire/commit/1f02594833dd2677a7fdd2a54734b20d8d04dcd2)

- _(zmq)_ REQ send times out like recv [_(67bd27b)_](https://github.com/adamsrnmsu/ferrofire/commit/67bd27b1745e7ae109e7641a31712e39bd406484)

- _(pull)_ validate tags at startup, rate-limited ERR log, order-preserving dedup, skip missed ticks, cap tags per READ [_(7355fd7)_](https://github.com/adamsrnmsu/ferrofire/commit/7355fd71217580da974b1254f169bebe501b02d3)

- _(nng)_ send each publish cycle as one message; configurable PUB send buffer [_(ebcba0e)_](https://github.com/adamsrnmsu/ferrofire/commit/ebcba0e4df155f5a94cdd3817df285ce8fe192c2)

- _(bench)_ do not count the kernel's multicast loop copy as wire traffic; add report script and README [_(bc10a07)_](https://github.com/adamsrnmsu/ferrofire/commit/bc10a07cee13f9688ea4db3ee1c901f5192f9aed)

- clear clippy warnings (as_chunks, NaN-safe comparisons, char patterns) [_(684196a)_](https://github.com/adamsrnmsu/ferrofire/commit/684196a421327287bb755cb582b920078ea0a11a)

### 🚜 Refactor

- _(scpi)_ split the functions the CRAP gate named; close the gaps mutation testing found [_(85d8f77)_](https://github.com/adamsrnmsu/ferrofire/commit/85d8f779a3bae2815f785d6ba94c070d14a8f725)

- _(fd)_ share the named-point write check and its config parsing between modules [_(bfc3abb)_](https://github.com/adamsrnmsu/ferrofire/commit/bfc3abbbd90b9f686ba869124c2198471d15d127)

- _(mqtt)_ Link and host_port to keep CRAP below 10 (ww-otj.56) [_(7094b1e)_](https://github.com/adamsrnmsu/ferrofire/commit/7094b1e6b0940fc4b6545231ca5385c1e993d9a0)

- _(mqtt)_ split parse/num/write for CRAP < 10, reuse bennu::fmt_value; deny ignores for rumqttc's unused webpki 0.102 (ww-otj.56) [_(e638a6d)_](https://github.com/adamsrnmsu/ferrofire/commit/e638a6dbcfe19c712c3bc4eec86bdacc53e33ed8)

- _(iccp)_ no unreachable branch in the transfer-set timers [_(cddca7f)_](https://github.com/adamsrnmsu/ferrofire/commit/cddca7f054edd2f880ef40b90caf9a5f331beea0)

- confine unsafe to sys and simulink::ipc, deny elsewhere (ww-otj.36) [_(fadc4e4)_](https://github.com/adamsrnmsu/ferrofire/commit/fadc4e401e2d21b8b2c5e8e0378ff6babb84dde8)

- drop the nng transport; seq pseudo-tags, sync publish, per-RTU endpoints (ww-otj.13, .14, .15, .16) [_(5dba478)_](https://github.com/adamsrnmsu/ferrofire/commit/5dba478c3219811bba06264d2a17841fd616449c)

- main dispatches on split_first, Rng::from_seed, daemonize forks before chdir [_(ac2e88e)_](https://github.com/adamsrnmsu/ferrofire/commit/ac2e88e4f3a8b0e65c8e7fd36540105125d8e229)

- share with_nul and usage_exit between providers and the CLI [_(6150f67)_](https://github.com/adamsrnmsu/ferrofire/commit/6150f67eb57cd0e9cff03411b29a06e5efc43e77)

- lower the remaining CC-10 functions; test multicast setup, run args and inline bus types [_(f936ec1)_](https://github.com/adamsrnmsu/ferrofire/commit/f936ec1f0516f61e9d2749d1dafa2ee4da554a6a)

- split the case parsers (py/m matrices, inline rows) into small functions [_(335be54)_](https://github.com/adamsrnmsu/ferrofire/commit/335be541f5579c759cfe425ceaeae74319cc50c1)

- table-driven expression operators and functions; split the lexer and call parser [_(22b9c8a)_](https://github.com/adamsrnmsu/ferrofire/commit/22b9c8aef05a47595fbf7fd88841abcdea7dbbb6)

- split the power-flow solver into one-purpose functions [_(a30e7a2)_](https://github.com/adamsrnmsu/ferrofire/commit/a30e7a2357fe037fbd1ccfa2e6c8163c4c006374)

- make Power tags data (Tab/Flag/F + field tables) instead of two 36-arm matches [_(7492acf)_](https://github.com/adamsrnmsu/ferrofire/commit/7492acf14f1f6b35cbf88a2e163f0121b6a65920)

- split Model::load_in and apply_writes into single-purpose loaders [_(cbe2a3f)_](https://github.com/adamsrnmsu/ferrofire/commit/cbe2a3f730483adf93086487863ebb4c64f0845d)

- split bennu run, pypower cli/reply, check and simulink main; test the binaries end to end [_(ac5d11a)_](https://github.com/adamsrnmsu/ferrofire/commit/ac5d11a5abe9737b8bce14689befd889984f5943)

### 📚 Documentation

- SCPI server and client (config, command reference, testing, plan row, README) [_(ba3119c)_](https://github.com/adamsrnmsu/ferrofire/commit/ba3119c0682a45c2aaaff2caba0644477f118397)

- _(testing)_ MQTT mutation result and conformance numbers (ww-otj.56) [_(2ff867d)_](https://github.com/adamsrnmsu/ferrofire/commit/2ff867dd161db5993e90405e716df6fab9f9cea4)

- _(iccp)_ peers, real captures, what still fails and why; 12-bit features, TASE2_Version, nesting (ww-otj.61, .62, .63, .67) [_(2d8e925)_](https://github.com/adamsrnmsu/ferrofire/commit/2d8e9251d0980296a9efe33bcf3905c27e1bcc77)

- _(mqtt)_ config reference, Sparkplug schema, testing.md section, README and plan status (ww-otj.56) [_(6a149aa)_](https://github.com/adamsrnmsu/ferrofire/commit/6a149aa28e4c6f42e17da07790e25faa4ed6807f)

- _(modbus)_ record stock applying unacknowledged writes ~15 s after the provider goes silent (ww-otj.57) [_(0e10dfb)_](https://github.com/adamsrnmsu/ferrofire/commit/0e10dfb3ecc30ed13362745d0fa7cd4cdc4a603a)

- charts for every comparison, results.md rewritten (what vs what, conditions, unit) [_(49af6ad)_](https://github.com/adamsrnmsu/ferrofire/commit/49af6ad5698e26549eb175944eb56af7a5c9cfab)

- testing strategy per component and protocol, with gaps and ideas (ww-otj.53) [_(cc1f092)_](https://github.com/adamsrnmsu/ferrofire/commit/cc1f09268a141bbd7c4869018595f764bc8d33af)

- ferrofire top screenshot in the README, live tool results in results.md [_(0c8a2e5)_](https://github.com/adamsrnmsu/ferrofire/commit/0c8a2e5f1bd582ad3b0bda8b23f1dc22265c8089)

- _(live-tools)_ live run of probe, doctor, log and top on the waterway range with stock bennu RTUs, captures and scripts (ww-otj.40) [_(39b439f)_](https://github.com/adamsrnmsu/ferrofire/commit/39b439f5703f8de2d2716a16a63fb3b18ec3483b)

- _(iec61850)_ server, GOOSE capabilities, shared MMS layer, spike result, harness notes (ww-otj.45) [_(e520b09)_](https://github.com/adamsrnmsu/ferrofire/commit/e520b095f9e5a4dd3cda0a8dce64c12f10652bea)

- _(probe)_ record and its replay into check (ww-otj.26) [_(b8ed530)_](https://github.com/adamsrnmsu/ferrofire/commit/b8ed530861ff942c7e7f3035dface79d0f7b8cd0)

- field-device protocol plan (parity with stock bennu, tiers, architecture, crates, phases) [_(05156d8)_](https://github.com/adamsrnmsu/ferrofire/commit/05156d8e526a4235211f45dbd47b96c5a1f80c48)

- _(readme)_ explain the three range layers, what bennu is, and what ferrofire replaces [_(cbe96a8)_](https://github.com/adamsrnmsu/ferrofire/commit/cbe96a86ee9881d0f50ab6e7f359b223389e6130)

- results at a glance (live range hour, freshness, loss, faults, fan-out) [_(f48d443)_](https://github.com/adamsrnmsu/ferrofire/commit/f48d443601b8fbe4e6ebc0569b128083fa7feb22)

- _(bench)_ after-ww-d4a table, netem reorder cells re-run with the order-tolerant receiver (ww-d4a) [_(79c8134)_](https://github.com/adamsrnmsu/ferrofire/commit/79c813446fbea3e94f85b9c701f95c4b7cb1ffdd)

- loss is not healed within one period; (1-p)^D model, per-tag staleness, IGMP snooping (ww-d4a) [_(c856707)_](https://github.com/adamsrnmsu/ferrofire/commit/c8567074a575942a6039134faf1f934fb9b06999)

- _(bench)_ live captures go into the repo; mark current live numbers as uncommitted samples; document pull-bridge hardening [_(17aa0b4)_](https://github.com/adamsrnmsu/ferrofire/commit/17aa0b45b68603d3f857a673dd7126f8ca8d84d3)

- _(bench)_ live waterway-arm64 pull-bridge check (ww-otj.10) [_(fdbda43)_](https://github.com/adamsrnmsu/ferrofire/commit/fdbda43bd4dba24ea662e48b7a43963c52946d05)

- _(bench)_ after-fix runs and before/after table for the nng one-message publish (ww-a8n) [_(d60de65)_](https://github.com/adamsrnmsu/ferrofire/commit/d60de655dfcc2eee0aaa30f69aa7836fc9b45321)

- _(bench)_ correct zmq vs nng analysis; show nng latency bimodality per run [_(92bfc45)_](https://github.com/adamsrnmsu/ferrofire/commit/92bfc4587936251d1a15d43ffbd4bc43050dd3ef)

- _(bench)_ zmq vs nng comparison at 10/50/100/800 tags (48 runs, raw data, charts, report) [_(b083c90)_](https://github.com/adamsrnmsu/ferrofire/commit/b083c9068233bd139660845fedb495bb452ce95f)

- record the gates after the transport work [_(16626bb)_](https://github.com/adamsrnmsu/ferrofire/commit/16626bb41efb2982f2623f56a70690f93e240824)

- transport table, frontends table and diagram labels [_(4d9e205)_](https://github.com/adamsrnmsu/ferrofire/commit/4d9e20545f7fa12dda1bc9cc1cb6feb5f0fa9a97)

- record the ub-mode quality pass (before and after) and the real gates in the README [_(ca328d8)_](https://github.com/adamsrnmsu/ferrofire/commit/ca328d8ddf9418f4390487152c9dd91da4ea93ce)

- add ferrofire logo to docs and README [_(9356cf7)_](https://github.com/adamsrnmsu/ferrofire/commit/9356cf786e171de1f3fa455302e4ad9a0f722345)

- rewrite README as bullets with a system diagram; finish rb- to ff- rename [_(220336e)_](https://github.com/adamsrnmsu/ferrofire/commit/220336e8df2f9f8844ed7779e89606c787fe4346)

- field device (bennu-field-deviced drop-in) spec + stock conformance probes [_(bb5675b)_](https://github.com/adamsrnmsu/ferrofire/commit/bb5675bd5908867f15f5c97ac1f6925686bb4da1)

- add README with name and tagline [_(9ee9271)_](https://github.com/adamsrnmsu/ferrofire/commit/9ee9271f6de16d037d6c64bbfee7acdc765d06a1)

### 🎨 Styling

- cargo fmt [_(ab8c4f4)_](https://github.com/adamsrnmsu/ferrofire/commit/ab8c4f410fd7144638d09b6b96b0488ab0969abc)

### 🧪 Testing

- _(scpi)_ the client against a foreign CRLF responder [_(71aeced)_](https://github.com/adamsrnmsu/ferrofire/commit/71aeced91d5fda90bf913359a2da510b1bc6d683)

- _(conformance)_ SCPI harness with PyVISA, lxi-tools and ferrofire scpi --check [_(361f50d)_](https://github.com/adamsrnmsu/ferrofire/commit/361f50ddec8afef3abb718bdbbb953e606f97e9c)

- _(scpi)_ transcript golden, socket tests and fuzz target fd_scpi [_(e8356a5)_](https://github.com/adamsrnmsu/ferrofire/commit/e8356a5d59cb1ab3d67044089e36267f3bc2ad91)

- _(conformance)_ independent peers for IEC 61850 and DNP3, public capture checks, peer search results (ww-otj.55, ww-otj.72) [_(e774719)_](https://github.com/adamsrnmsu/ferrofire/commit/e774719c7a719ec7b6a902af597dc61d104fcc0b)

- _(mms)_ nesting negotiation over proposals below, at and above ours; peer-limit xfails name ww-c43 [_(28a1b57)_](https://github.com/adamsrnmsu/ferrofire/commit/28a1b573104f13b95e9853ee9be3b30fe2118219)

- _(mqtt)_ a broker certificate from another CA is refused; document the oversize retained-command limit (ww-otj.56) [_(5ec2dfd)_](https://github.com/adamsrnmsu/ferrofire/commit/5ec2dfdf1bb473ccf1f58583ad8ba182a8b0e9f9)

- _(mqtt)_ clean session, prompt stop, unreadable TLS files; unix_ms and retained branch simplified (ww-otj.56) [_(60478f5)_](https://github.com/adamsrnmsu/ferrofire/commit/60478f5ddb55df466d4a1650980e248b29ad8da5)

- _(iccp)_ independent peers in the harness, both directions, and the real captures (ww-otj.67) [_(ab6bc2c)_](https://github.com/adamsrnmsu/ferrofire/commit/ab6bc2c93884384bb26eab11ca3b0537b0808a6d)

- _(conformance)_ PROTO=mqtt with Mosquitto, Paho, Tahu host, tshark and Zeek (ww-otj.56) [_(7e3d603)_](https://github.com/adamsrnmsu/ferrofire/commit/7e3d603300de56dceb8b40c356b9f769cf5bc241)

- insta snapshots of probe, doctor, explain, log and top --once output, text and json (ww-otj.38) [_(03e97ee)_](https://github.com/adamsrnmsu/ferrofire/commit/03e97ee4155b9ee8d511c743d8c56750756a6570)

- _(fuzz)_ cargo-fuzz targets for the REP handler, datagram receiver, expr parser and model YAML, with a CI smoke run (ww-otj.37) [_(3f82213)_](https://github.com/adamsrnmsu/ferrofire/commit/3f8221370b92ad4f19f0aa6f9030f89a8b042e6a)

- _(dnp3)_ config parse errors, stock-mode smoke script (ww-otj.44) [_(0dd0790)_](https://github.com/adamsrnmsu/ferrofire/commit/0dd0790c4534418422c3ef0543559e107cd7fa14)

- _(dnp3)_ the stock dnp3-client reads brkr:true and load-power:400.5 from our outstation (SPEC 8.5, ww-otj.44) [_(220c023)_](https://github.com/adamsrnmsu/ferrofire/commit/220c0236abb4e451ae6167f6eea67178808e2314)

- _(dnp3)_ harness config with a direct analog output; SPEC 4.2.1 findings; README for differential and DUT=rust (ww-otj.44) [_(a50f831)_](https://github.com/adamsrnmsu/ferrofire/commit/a50f83189c6eaaa1c629584b060ac9f04dd12f9b)

- _(fd)_ robustness tests, fuzz targets, crap/dry refactors (ww-otj.42) [_(4704512)_](https://github.com/adamsrnmsu/ferrofire/commit/4704512ba804bc4025ea506b21bbccdf91a04339)

- _(pull)_ nng-only variant needs a tcp publish endpoint in the unknown-tag test [_(6cb36cb)_](https://github.com/adamsrnmsu/ferrofire/commit/6cb36cbd8cfa5e9e811ff50d21b4f1325679fc86)

- make the IPC and daemon tests safe under concurrent cargo test runs; pin the write tolerance [_(4d980f5)_](https://github.com/adamsrnmsu/ferrofire/commit/4d980f5742a3e8dad84fa307baca25ce508c96e2)

- cover the last uncovered mutation sites; parent of daemonize exits via exit() so its coverage is recorded [_(6fdaff1)_](https://github.com/adamsrnmsu/ferrofire/commit/6fdaff1b75257631547661a4d3e0e3cb063bbb9a)

### 🧹 Chore

- untrack __pycache__ and ignore it [_(ca0ffe3)_](https://github.com/adamsrnmsu/ferrofire/commit/ca0ffe3f663b583ac50ba741c52f3dd2c28ca97c)

- prek hooks (hygiene, codespell, shellcheck, zizmor, conventional commits, cargo fmt) [_(960db25)_](https://github.com/adamsrnmsu/ferrofire/commit/960db25e6870d05d1f497ddd6ac38ad730508b91)

### ⏩ CI/CD

- _(release)_ run build and publish when the release job is skipped [_(a9f73fb)_](https://github.com/adamsrnmsu/ferrofire/commit/a9f73fba8cd52e976cbbdf9da308b45541405a90)

- release automation (Releasaurus release PR, static musl binaries, weekly nightly prerelease) [_(3cf1802)_](https://github.com/adamsrnmsu/ferrofire/commit/3cf1802a9a970e0311e7c65bc3e8045a596514e2)

- run make check on ubuntu-24.04-arm [_(2900e61)_](https://github.com/adamsrnmsu/ferrofire/commit/2900e6114c7f264a340dcbae19167f5923d955b5)

### ⚙️ Miscellaneous Tasks

- cargo-deny (licences, advisories, bans) in make check and CI [_(5521cd4)_](https://github.com/adamsrnmsu/ferrofire/commit/5521cd482a945eb18aa717cef6d93b4e565e7bb0)

- pin toolchain (rust-toolchain.toml) and declare rust-version [_(7846dad)_](https://github.com/adamsrnmsu/ferrofire/commit/7846dad9ec128d97faea64f05e32ec98c93be7b6)

- refuse to build or test while make mutate rewrites src/ [_(f779594)_](https://github.com/adamsrnmsu/ferrofire/commit/f7795949434bc05e8de1298b777f60c5a46cf16d)

- make variants and CI build the zmq-only and nng-only binaries; build-linux.sh takes CARGO_FLAGS [_(ad844d3)_](https://github.com/adamsrnmsu/ferrofire/commit/ad844d37a2c3e7d3daac17900aefa8a7c4f0a980)

- add the nng crate and the zmq/nng cargo features, cmake in the ff-rust image [_(0975171)_](https://github.com/adamsrnmsu/ferrofire/commit/0975171ca2660565135a978fc028c73eac5d114f)

- Makefile quality gates and container tooling for ub-mode [_(b6f6dfc)_](https://github.com/adamsrnmsu/ferrofire/commit/b6f6dfce01bcfd62f8c7885cee319229c3d70849)

- Phase 0: engine core, expression parser, waterway as a model file [_(cf47f26)_](https://github.com/adamsrnmsu/ferrofire/commit/cf47f2695e9dc9f1bd605f24f274b2f48fe5b85c)

- Phase 2: native bennu provider (ZMQ REP, UDP RADIO framing, libstdc++ group hash, chunking), rustbelt run, conformance script [_(81e2354)_](https://github.com/adamsrnmsu/ferrofire/commit/81e2354b337157ca865905f624fbe2e257cb8f04)

- Phase 1: AC/DC power flow (PYPOWER port), case parsers, PYPOWER tag vocabulary, power.drive, islands, pump-station model [_(1c1eb24)_](https://github.com/adamsrnmsu/ferrofire/commit/1c1eb248d2a9eb7b755dcc15015c8f551e3eaf43)

- Rename rustbelt to ferrofire (crate, binary, deploy, docs, tests) [_(8a2ef4e)_](https://github.com/adamsrnmsu/ferrofire/commit/8a2ef4e2142a3a64e6ede02fd6853b8efce1afd7)

- Phase 3: pybennu-power-solver drop-in (INI, daemon verbs, pidfile/logs, noise, ACK tag:value), image overlay recipe, conformance vs stock PyPower [_(0456dbe)_](https://github.com/adamsrnmsu/ferrofire/commit/0456dbef713a1d02f77587a4ff07a8dc7f8c803e)
