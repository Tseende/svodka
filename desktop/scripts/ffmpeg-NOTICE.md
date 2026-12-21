# FFmpeg and LAME

svodka runs FFmpeg as a separate executable. The bundled build uses the LGPL configuration of FFmpeg and the LGPL LAME library to encode MP3 chunks for optional cloud transcription. The full license texts and the corresponding unmodified source archives are included in this directory.

Source releases: [FFmpeg](https://ffmpeg.org/releases/) and [LAME](https://lame.sourceforge.io/download.php). The LAME source archive is downloaded from [SourceForge](https://sourceforge.net/projects/lame/files/lame/4.0/).

To rebuild the included executable, copy these files into a writable directory and run `bash build-ffmpeg.sh ffmpeg-9.1.tar.xz lame-4.0.tar.gz`. Use the Xcode command line tools and `pkgconf` on macOS, or MSYS2 UCRT64 with GCC, `diffutils`, `make` and `pkgconf` on Windows. The executable is written to `ffmpeg-src/`.
