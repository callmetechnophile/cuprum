Name:           cuprum-hpc
Version:        0.1.0
Release:        1%{?dist}
Summary:        Cuprum HPC control-plane daemons (controller, node agent, MCP bridge)
License:        MIT
URL:            https://github.com/callmetechnophile/cuprum

BuildRequires:  systemd-rpm-macros
Requires:       systemd
Requires:       podman

%description
Production single-cluster HPC control-plane binaries for Cuprum:
cuprum_controller (mTLS + Prometheus /metrics), cuprum_agent (persistent
heartbeat & bounded SQLite spool), and cuprum_mcp, together with hardened
systemd unit files for Rocky Linux, AlmaLinux, and RHEL clusters.

%prep
# Binaries are pre-built by the release pipeline from the pinned Rust workspace.

%build
# No-op: expects pre-built binaries under %{_sourcedir}/bin

%install
rm -rf %{buildroot}
install -d -m 0755 %{buildroot}%{_bindir}
install -d -m 0755 %{buildroot}%{_unitdir}
install -d -m 0750 %{buildroot}%{_sysconfdir}/cuprum

install -m 0755 %{_sourcedir}/bin/cuprum_controller %{buildroot}%{_bindir}/cuprum_controller
install -m 0755 %{_sourcedir}/bin/cuprum_agent %{buildroot}%{_bindir}/cuprum_agent
install -m 0755 %{_sourcedir}/bin/cuprum_mcp %{buildroot}%{_bindir}/cuprum_mcp

install -m 0644 %{_sourcedir}/cuprum-controller.service %{buildroot}%{_unitdir}/cuprum-controller.service
install -m 0644 %{_sourcedir}/cuprum-agent.service %{buildroot}%{_unitdir}/cuprum-agent.service

%post
%systemd_post cuprum-controller.service cuprum-agent.service

%preun
%systemd_preun cuprum-controller.service cuprum-agent.service

%postun
%systemd_postun_with_restart cuprum-controller.service cuprum-agent.service

%files
%license LICENSE
%{_bindir}/cuprum_controller
%{_bindir}/cuprum_agent
%{_bindir}/cuprum_mcp
%{_unitdir}/cuprum-controller.service
%{_unitdir}/cuprum-agent.service
%dir %attr(0750,root,root) %{_sysconfdir}/cuprum

%changelog
* Tue Dec 29 2026 Cuprum Maintainers <maintainers@cuprum.local> - 0.1.0-1
- Initial HPC control-plane RPM packaging (controller, agent, MCP, hardened systemd units)
