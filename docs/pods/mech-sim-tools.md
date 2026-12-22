# mech-sim-tools Pod: Ansys and PyAnsys Engineering Simulation

**Status:** Proposed pod catalog and installation contract. This does not claim that the pod, Ansys solvers, or licenses are currently installed or operational.

## 1. Purpose

mech-sim-tools is the Cuprum pod for Python-driven mechanical, fluids, electronics, optics, multiphysics, materials, and simulation-data workflows built around the official Ansys Python ecosystem (PyAnsys).

It provides isolated Python environments, compatibility profiles, automation entry points, and integration with separately provisioned Ansys products. It does not redistribute proprietary Ansys solver binaries, bypass license checks, or imply that a Python client library is itself a solver.

Install on demand with: cuprum install mech-sim-tools

The installer must show the selected profile, package set, estimated download/storage, Python version, host/architecture compatibility, external product requirements, and license requirements before making changes.

## 2. Installation model

### Build for real
- Rootless OCI container image with reproducible, version-pinned Python environments.
- Separate optional dependency groups so users install only the engineering domains they need.
- Compatibility lockfile generated from an explicitly selected PyAnsys release/metapackage version.
- Runtime checks for Python version, architecture, external Ansys product endpoints, solver executables where applicable, and license reachability.
- Workspace mount for scripts, geometry, input decks, result files, and reports.
- Explicit network policy for PyPI, approved Ansys services, license servers, and remote solver endpoints.
- Provenance: image digest, package lockfile, PyAnsys release, and detected external product versions.

### Mock/Integrate
- Ansys solver products and license management: integrate with customer-provided installations and authorized license servers.
- Remote Ansys services and gRPC endpoints: connect only when configured and authorized.
- Native host installation: defer unless a specific Ansys product and Linux distribution combination is vendor-supported and qualified.
- GPU acceleration: detect and request explicit GPU authorization; do not assume a Python package or host driver makes a solver GPU-capable.

### Cut entirely
- Bundling or redistributing proprietary Ansys solver binaries without redistribution rights.
- Claiming pip installation provides Mechanical, Fluent, CFX, LS-DYNA, AEDT, Lumerical, or other licensed solver executables.
- Installing every Ansys package and every optional dependency by default.
- Downloading unofficial wheels, patching license checks, or bypassing vendor licensing.
- Enabling privileged containers or unrestricted host mounts as a shortcut.

## 3. Tool catalog

The pod catalog tracks the official PyAnsys project catalog and selected compatible PyAnsys metapackage release. Exact package names and versions must be resolved from selected upstream release metadata at build time; do not hard-code stale versions into an unversioned manifest.

### 3.1 Core solver and product automation interfaces

| Python interface | Domain | Function | External product / service |
|---|---|---|---|
| PyMechanical (ansys-mechanical-core) | Structural mechanics | Automate Ansys Mechanical workflows | Mechanical session and applicable license |
| PyMAPDL (ansys-mapdl-core) | Structural mechanics | Drive Mechanical APDL | MAPDL solver and applicable license |
| PyFluent (ansys-fluent-core) | CFD | Automate Fluent meshing and solver workflows | Fluent session and applicable license |
| PyCFX (ansys-cfx-core) | CFD | Python interface to CFX | CFX installation/session and license |
| PyDYNA (ansys-dyna-core) | Explicit dynamics | Build LS-DYNA input decks, submit runs, post-process | LS-DYNA solver and license |
| PyAEDT (pyaedt) | Electronics / electromagnetics | Automate Ansys Electronics Desktop | AEDT products such as HFSS, Maxwell, Q3D, SIwave |
| PyEDB (pyedb, ansys-edb-core) | PCB / electronics | Work with Electronics Database | EDB/AEDT-compatible installation |
| PyLumerical (ansys-lumerical-core) | Photonics / optics | Automate Lumerical products | Lumerical product and license |
| PyMotorCAD (ansys-motorcad-core) | Electric machines | Automate Motor-CAD workflows | Motor-CAD product and license |
| PyRocky (ansys-rocky-core) | Particle / granular simulation | Interface with Rocky PrePost/API workflows | Rocky product and license |
| PySpeos (ansys-speos-core) | Optical systems | Automate Speos workflows | Speos product and license |
| PyTurboGrid (ansys-turbogrid-core) | Turbomachinery | Automate TurboGrid workflows | TurboGrid product and license |
| PySystemCoupling (ansys-systemcoupling-core) | Multiphysics | Orchestrate coupled solver workflows | System Coupling and participating solvers |
| PyWorkbench (ansys-workbench-core) | Workbench automation | Automate Workbench workflows | Workbench and participating products |
| PyACP (ansys-acp-core) | Composites | Automate Composite PrepPost workflows | ACP product and license |
| PyAdditive (ansys-additive-core) | Additive manufacturing | Interface with Ansys Additive workflows | Additive product/service and license |
| PySherlock (ansys-sherlock-core) | Electronics reliability | Automate Sherlock workflows | Sherlock product and license |

### 3.2 Meshing, geometry, and preprocessing

| Python interface | Function | External dependency |
|---|---|---|
| PyAnsys Geometry (ansys-geometry-core) | Geometry creation/manipulation through Ansys Geometry services | Geometry service / supported installation |
| PyPrimeMesh (ansys-meshing-prime) | Surface and volume meshing | Prime Server / supported meshing runtime |

### 3.3 Results, post-processing, and visualization

| Python interface | Function | Notes |
|---|---|---|
| PyDPF-Core (ansys-dpf-core) | DPF data access and custom result processing | DPF server/runtime compatibility applies |
| PyDPF-Post (ansys-dpf-post) | Higher-level post-processing | Compatible DPF components required |
| PyDPF Composites (ansys-dpf-composites) | Composite result post-processing | Specialized optional group |
| PyMAPDL Reader (ansys-mapdl-reader) | Read legacy MAPDL result files | Reader only; does not run MAPDL |
| PyEnSight (ansys-pyensight-core) | Simulation visualization and post-processing | EnSight runtime/product requirements apply |
| PyFluent Visualization (ansys-fluent-visualization) | Fluent-specific visualization | Optional Fluent visualization dependencies |
| PyDynamicReporting (ansys-dynamicreporting-core) | Reporting and report database automation | Dynamic Reporting service/product as applicable |

### 3.4 Optimization, digital engineering, and connected workflows

| Python interface | Function | External dependency |
|---|---|---|
| PyOptiSLang (ansys-optislang-core) | Design exploration and optimization | optiSLang product/service |
| PyModelCenter (ansys-modelcenter-workflow) | ModelCenter workflow integration | ModelCenter product/service |
| PyTwin (pytwin) | Digital twin consumption workflows | Supported twin deployment services |
| PySimAI (ansys-simai-core) | SimAI workflows | SimAI service and account entitlement |
| PyHPS (ansys-hps-client) | HPC Platform Services client | HPS deployment and entitlement |
| PySTK (ansys-stk) | Digital mission engineering and systems analysis | STK product and license |
| PyGranta (pygranta) | Materials data and Granta MI workflows | Granta MI service and entitlement |
| PyPIM (ansys-platform-instancemanagement) | Product Instance Management API | Supported Ansys platform services |
| PySAM SysML2 (ansys-sam-sysml2) | SysML v2 model workflows | Supported SysML v2 service/tooling |

### 3.5 Shared libraries

The upstream metapackage also includes shared components and utilities such as Ansys tools packages, file-transfer helpers, visualization interfaces, protocol helpers, and variable interoperability libraries. Resolve these as dependencies of the selected package set. Do not expose every low-level component as a separate user-facing simulation tool.

## 4. User-selectable profiles

Do not install every optional group by default.

| Profile | Package families | Intended use |
|---|---|---|
| mechanical | PyMechanical, PyMAPDL, PyDPF-Core, PyDPF-Post, MAPDL Reader, Geometry, PrimeMesh | Structural analysis and results |
| fluids | PyFluent, PyCFX, PyTurboGrid, PrimeMesh, DPF, Fluent Visualization | CFD and turbomachinery |
| electronics | PyAEDT, PyEDB, PyMotorCAD, PySherlock | Electronics, PCB, EM and electric machines |
| multiphysics | PySystemCoupling plus selected solver clients and DPF | Coupled simulations |
| explicit-dynamics | PyDYNA and relevant result-processing tools | LS-DYNA workflows |
| optics-photonics | PyLumerical, PySpeos | Photonics and optical systems |
| particles | PyRocky | Particle and granular simulation |
| composites-additive | PyACP, PyDPF Composites, PyAdditive | Composites and additive workflows |
| optimization | PyOptiSLang, PyModelCenter | Optimization and workflow orchestration |
| digital-engineering | PySTK, PyTwin, PySimAI, PySAM SysML2 | Mission engineering and digital twins |
| materials-reporting | PyGranta, PyDynamicReporting, PyEnSight | Materials data, reporting and visualization |
| hpc-client | PyHPS and required transfer utilities | Ansys HPC Platform Services integration |

The proposed configuration interface is: cuprum pod configure mech-sim-tools --profile mechanical,fluids

This command must not be advertised as available until the CLI parser implements it. Provide equivalent explicit flags/configuration for non-interactive use.

## 5. Compatibility and licensing rules

- Pin a coherent upstream PyAnsys metapackage release or validated package lock. Do not independently upgrade arbitrary PyAnsys libraries outside the compatibility set.
- Treat the official PyAnsys metapackage as a compatibility bundle, not a requirement to install every package in the bundle. Generate profile-specific lockfiles from its release constraints.
- Validate Python version, Linux distribution, CPU architecture, and required external product/server versions for each package.
- Refresh the inventory from official PyAnsys project documentation and the official ansys/pyansys metapackage source for every pod release.
- A Python client may connect to a separately installed solver, remote service, or supported server. It does not necessarily contain the solver.
- License checks remain with the vendor product/service. Cuprum must not store, proxy, share, or fabricate license entitlements.
- Keep credentials and license configuration in the user's approved secret store; never bake them into images or project files.
- Some products may be Windows-only, require a GUI, require a remote Windows host, or have platform restrictions. Mark them unavailable on unsupported Linux hosts; containerization does not remove vendor platform restrictions.
- No claim of full Ansys product coverage until every catalog entry has a verified upstream package, platform matrix, external dependency declaration, and smoke test.

## 6. Runtime security and resource policy

- Rootless Podman only by default.
- No implicit privileged mode, host PID namespace, unrestricted host filesystem mount, or host container socket mount.
- Network access denied by default and granted per workflow to documented PyPI/vendor/license/service endpoints.
- GPU access is opt-in and validated against the specific solver/product, driver, runtime, and device requirements.
- CPU, memory, disk, process, and wall-time limits are declared per profile and overridable only through authorized policy.
- Large solver runs should use configured remote solver/HPC integration where supported; do not imply a workstation container is a cluster scheduler.
- Record execution inputs, package lock, image digest, PyAnsys release, external product version (when discoverable), license-server endpoint identity (never secrets), and output provenance.

## 7. Acceptance criteria

1. mech-sim-tools appears in the pod catalog as metadata-only until explicitly installed.
2. Installer presents profiles and package closure before download.
3. Default install does not install the complete PyAnsys metapackage or proprietary solver products.
4. Every package is pinned and resolves from trusted upstream indexes with lock/hash metadata.
5. Each profile has a reproducible image build and SBOM.
6. Unsupported host/product combinations fail before modifying the host.
7. Smoke tests distinguish importability from solver connectivity and successful licensed execution.
8. Without an Ansys license, tests may validate imports and report solver unavailable/license not configured; they must not claim simulation success.
9. At least one integration test per supported solver interface runs against a vendor-supported solver/service and valid test license before the profile is declared qualified.
10. Pod upgrade, rollback, and removal preserve user projects, simulation inputs, results, and credentials.
11. No proprietary solver binaries or license material are included in published images unless redistribution rights are documented.

## 8. Upstream references

- PyAnsys project catalog: https://docs.pyansys.com/version/dev/projects.html
- PyAnsys metapackage and compatibility bundle: https://github.com/ansys/pyansys
- PyAnsys installation guidance: https://docs.pyansys.com/version/dev/getting-started/install.html

The catalog follows the official upstream ecosystem and must be refreshed against the selected release before each pod image is built.
