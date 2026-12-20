args = argv();
results_dir = args{1};

fs = 48000;
N = 4096;
t = (0:N-1) / fs;

% Dual-tone signal: 1 kHz desired signal + 12 kHz strong interferer
x = 1.0 * sin(2 * pi * 1000 * t) + 0.9 * sin(2 * pi * 12000 * t);

% Normalized window-method 65-tap FIR low-pass filter (fc = 3000 Hz)
M = 64;
fc_norm = 3000 / (fs / 2);
n = (-M/2):(M/2);
h = zeros(size(n));
for k = 1:length(n)
  if n(k) == 0
    h(k) = fc_norm;
  else
    h(k) = sin(pi * fc_norm * n(k)) / (pi * n(k));
  end
end
w = 0.54 - 0.46 * cos(2 * pi * (0:M) / M);
h = h .* w;
h = h / sum(h);

y = conv(x, h, "same");

X_mag = abs(fft(x));
Y_mag = abs(fft(y));
freqs = (0:(N/2-1)) * (fs / N);

[~, idx_peak] = max(Y_mag(1:N/2));
peak_hz = freqs(idx_peak);

[~, idx_1k] = min(abs(freqs - 1000));
[~, idx_12k] = min(abs(freqs - 12000));

pass_mag = max(Y_mag(max(1, idx_1k-2):min(N/2, idx_1k+2)));
stop_in = max(X_mag(max(1, idx_12k-2):min(N/2, idx_12k+2)));
stop_out = max(Y_mag(max(1, idx_12k-2):min(N/2, idx_12k+2)));
atten_db = 20 * log10((stop_in + 1e-12) / (stop_out + 1e-12));

fid = fopen(fullfile(results_dir, "dsp_summary.json"), "w");
fprintf(fid, "{\"domain\":\"rf_dsp\",\"tool\":\"gnu_octave\",\"fs_hz\":%d,\"peak_hz\":%.3f,\"passband_mag\":%.3f,\"stopband_attenuation_db\":%.3f}\n", fs, peak_hz, pass_mag, atten_db);
fclose(fid);

fid2 = fopen(fullfile(results_dir, "spectrum.csv"), "w");
fprintf(fid2, "freq_hz,input_mag,filtered_mag\n");
for k = 1:512
  fprintf(fid2, "%.3f,%.6f,%.6f\n", freqs(k), X_mag(k), Y_mag(k));
end
fclose(fid2);
