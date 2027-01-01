<p align="center">
  <a href="https://fleetify.dev"><picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/icons/logo-mark-light.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/icons/logo-mark-dark.svg">
    <img src="assets/icons/logo-mark-dark.svg" alt="Fleetify logosu" width="96" height="96">
  </picture></a>
</p>

<h1 align="center">Fleetify</h1>

<p align="center">
  <b>Her model. Her ajan. Tek pencere.</b><br>
  Yapay zekâ ajanları için komuta merkezi. Claude Code, Codex, OpenCode ve diğerlerini tek ekrandan başlatın, yönlendirin ve takip edin.
</p>

<p align="center">
  <a href="https://github.com/fleetifydev/fleetify/releases/latest"><img alt="Son sürüm" src="https://img.shields.io/github/v/release/fleetifydev/fleetify"></a>
  <a href="https://github.com/fleetifydev/fleetify/releases"><img alt="İndirme" src="https://img.shields.io/github/downloads/fleetifydev/fleetify/total"></a>
  <a href="https://github.com/fleetifydev/fleetify/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/fleetifydev/fleetify/actions/workflows/ci.yml/badge.svg?branch=main"></a>
  <a href="https://scorecard.dev/viewer/?uri=github.com/fleetifydev/fleetify"><img alt="OpenSSF Scorecard" src="https://api.scorecard.dev/projects/github.com/fleetifydev/fleetify/badge"></a>
  <a href="docs/LICENSING.md"><img alt="Lisans: FSL-1.1-ALv2" src="https://img.shields.io/badge/license-FSL--1.1--ALv2-blue"></a>
  <a href="https://discord.gg/ZNFEVHvGWy"><img alt="Discord sunucumuza katılın" src="https://img.shields.io/badge/Discord-join-5865F2?logo=discord&amp;logoColor=white"></a><br><br>
  <a href="https://fleetify.dev/tr/download"><b>İndir</b></a> · <a href="https://fleetify.dev">Web sitesi</a> · <a href="#kaynaktan-derleme">Kaynaktan derleme</a> · <a href="https://github.com/fleetifydev/fleetify/discussions">Discussions</a> · <a href="https://discord.gg/ZNFEVHvGWy">Discord</a> · <a href="CONTRIBUTING.md">Katkıda bulunma</a><br>
  <a href="README.md">English</a> · <b>Türkçe</b>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/fleet-hub-dark.png">
    <source media="(prefers-color-scheme: light)" srcset="docs/images/fleet-hub-light.png">
    <img alt="Fleet görünümü: kenar çubuğunda oturumlar, ortada Fleet sohbeti, sağda ise toplam harcama ve token sayısıyla birlikte her oturumun durumunu, harcamasını ve son etkinlikleri gösteren Fleet hub" src="docs/images/fleet-hub-dark.png">
  </picture>
</p>

## Fleetify ne yapar?

Birden fazla kodlama ajanıyla çalışmak; terminaller, branch'ler ve paneller arasında sürekli gidip gelmek, aralarındaki trafiği de sizin yönetmeniz demek. Fleetify hepsini tek pencerede toplar. Fleet hub her oturumun durumunu ve harcamasını gösterir, aradaki trafiği de Fleet üstlenir: ne istediğinizi söyleyin; doğru oturumu seçsin ya da yenisini başlatsın, görevlendirsin, gerekirse birkaçını paralel çalıştırsın ve sonuçları aynı sohbete getirsin. Her oturum yine açıp bakabileceğiniz normal bir oturumdur; isterseniz bir oturuma kendi git worktree'sini vererek paralel işleri birbirinden ayırabilirsiniz. Library, Marketplace, Routines, yerleşik tarayıcı ve MCP sidecar'larıyla ilgili ayrıntılar [İngilizce README](README.md)'de. Fleetify yaptığı commit'lere `Co-Authored-By: Fleetify` satırı, açtığı pull request'lerin sonuna da kısa bir not ekler; bunu **Settings → General → Attribution** bölümünden kapatabilirsiniz.

## Gereksinimler

- **Ücretsiz bir Fleetify hesabı.** Kendi derledikleriniz de dâhil, release derlemeleri giriş yapmanızı ister; oturumlarınız, kayıtlı API anahtarlarınız ve fleetify.dev paneliniz bu hesaba bağlıdır. `npm run dev:tauri:wt` ile başlatılan geliştirme derlemelerinde giriş adımı atlanır.
- **macOS 11 ve üstü, Windows 10/11 ya da Linux.** Linux'ta WebKitGTK 4.1 gerekir: Ubuntu 22.04, Debian 12 ve sonrası uygundur.
- **Bir ajan ya da model:** Claude Code, Codex ya da OpenCode gibi bir CLI ajanı, OpenAI ya da Anthropic gibi bir sağlayıcının API anahtarı veya bilgisayarınızda çalışan Ollama. Kurulum adımları [docs/AGENTS.md](docs/AGENTS.md) ve [docs/PROVIDERS.md](docs/PROVIDERS.md)'de.

## Kurulum

[Son sürümü](https://github.com/fleetifydev/fleetify/releases/latest) tek satırla kurabilirsiniz. macOS ya da Linux'ta:

```bash
curl -fsSL https://fleetify.dev/install.sh | sh
```

Windows'ta, PowerShell'de:

```powershell
irm https://fleetify.dev/install.ps1 | iex
```

Betik, bilgisayarınıza uygun dosyayı GitHub'daki sürümden indirir ve yalnızca sürümün `SHA256SUMS` dosyasıyla eşleşirse kullanır: macOS'ta Fleetify.app'i, Linux'ta AppImage dosyasını menü kaydıyla birlikte kurar; Windows'ta ise Fleetify'ı yalnızca sizin kullanıcı hesabınıza kuran yükleyiciyi çalıştırır. Betiğin seçenekleri (örneğin AppImage yerine `.deb` ya da `.rpm` kurmak) [docs/INSTALL.md](docs/INSTALL.md#install-with-one-line)'de.

Paketleri sürüm sayfasından kendiniz de indirebilirsiniz. Paketler macOS'ta kendinden imzalı, Windows'ta imzasızdır: macOS ilk açılışta **Privacy & Security** bölümünden bir kez izin vermenizi ister, Windows'ta ise SmartScreen bir uyarı gösterir. [docs/INSTALL.md](docs/INSTALL.md) her adımı ve indirdiğiniz dosyayı nasıl doğrulayacağınızı ayrıntılı anlatıyor.

## Kaynaktan derleme

Derlemek için Git, Node 22, Rust (stable, rustup ile) ve işletim sisteminize göre bazı paketler (CMake ve libclang dâhil) gerekir. Tam liste [CONTRIBUTING.md](CONTRIBUTING.md#development-setup)'de.

```bash
git clone https://github.com/fleetifydev/fleetify.git
cd fleetify
npm ci
npm run dev:tauri:wt   # debug derlemesi: ayrı veri klasörü, giriş adımı yok
```

İlk çalıştırma tüm Rust kodunu derlediği için biraz sürer. Kendi derlediğiniz bir release derlemesi de Fleetify hesabı ister.

## Gizlilik ve telemetri

**Dashboard sync** varsayılan olarak açıktır ve oturumlarınızı fleetify.dev panelinizde gösterir. Ajan, model, durum, token sayıları, maliyet, oturum başlığı ve proje klasörünün adı gibi bilgileri gönderir; kodunuzu, prompt'larınızı, komutlarınızı, tam dosya yollarını ya da API anahtarlarınızı asla göndermez. **Product analytics** (PostHog, AB sunucuları) siz açmadıkça kapalı kalır. Uygulamayı ilk açtığınızda ikisi de size sorulur; **Settings → General → Privacy** bölümünden istediğiniz zaman değiştirebilirsiniz. Gönderilen alanların tamamı [docs/ANALYTICS.md](docs/ANALYTICS.md)'de listeleniyor. Kullandığınız ajanlar ve model sağlayıcıları prompt'larınızı ve kodunuzu doğrudan ve kendi koşulları çerçevesinde alır. Sesle yazdırma varsayılan olarak Fleetify cloud üzerinden çalışır; **Settings → Voice** bölümünden kendi API anahtarınıza ya da **On-device** seçeneğine geçebilirsiniz.

[Kullanım Koşulları](https://fleetify.dev/legal/terms), Fleetify hesabınızı ve uygulamanın kullandığı bulut hizmetini düzenler; [Gizlilik Politikası](https://fleetify.dev/legal/privacy) ise uygulamanın ve fleetify.dev'in neleri topladığını anlatır.

## Topluluk ve lisans

- Sohbet etmek ve diğer kullanıcılarla tanışmak için [Discord sunucumuza katılın](https://discord.gg/ZNFEVHvGWy).
- Sorular için [Discussions → Q&A](https://github.com/fleetifydev/fleetify/discussions/categories/q-a), öneriler için [Discussions → Ideas](https://github.com/fleetifydev/fleetify/discussions/categories/ideas); hata bildirmek için [bir issue açın](https://github.com/fleetifydev/fleetify/issues/new/choose).
- Güvenlik açıklarını herkese açık bir issue'da değil, [SECURITY.md](.github/SECURITY.md)'de anlatıldığı gibi gizlice bildirin.
- İş birliği, basın ve kurumsal konular için: [hello@fleetify.dev](mailto:hello@fleetify.dev).
- Ticari lisans almak için: [sales@fleetify.dev](mailto:sales@fleetify.dev).
- Katkıya açığız: önce [CONTRIBUTING.md](CONTRIBUTING.md)'yi okuyun ve her commit'inize `git commit -s` ile sign-off ekleyin. Projede herkes [Davranış Kuralları](.github/CODE_OF_CONDUCT.md)'na uyar.

Fleetify, kaynak kodu erişilebilir (source-available) bir yazılımdır ve [Functional Source License, Version 1.1, ALv2 Future License](LICENSE) (FSL-1.1-ALv2) ile lisanslanmıştır ([NOTICE](NOTICE)). Kodu herkes okuyabilir, derleyebilir, değiştirebilir, paylaşabilir ve kendi işinde kullanabilir; yasak olan tek şey rakip kullanımdır: Fleetify'ın yerini alan ya da büyük ölçüde benzer işlevler sunan ticari bir ürün ya da hizmet. Her sürüm, yayımlanmasından iki yıl sonra Apache License 2.0 ile de kullanılabilir hale gelir. Fleetify'ın zekâsı, yani resmî uygulamadaki Fleet orkestrasyonu ve Auto yönlendirme, kapalı kaynaktır ve bu depoda yer almaz; bu depodan derlenen sürüm bütün ajanları, sağlayıcıları ve araçları çalıştırır; Fleet paneli resmî uygulamaya yönlendirir. Bireyler ile çalışan ve yüklenici sayısı 100'ün, bir önceki yılki geliri 1.000.000 USD'nin altında olan işletmeler, resmî Fleetify uygulamasını [Kullanım Koşulları](https://fleetify.dev/legal/terms) kapsamında kendi iç işleri için ücretsiz kullanabilir. Bunun ötesinde resmî uygulamanın kullanımı ve FSL'in izin vermediği her kullanım ticari lisans gerektirir: [sales@fleetify.dev](mailto:sales@fleetify.dev) adresine yazın. Cloud Agents gibi şirketlere yönelik özellikler ücretlidir. Önceki sürümler kendi lisanslarını korur: 0.4.0 ve önceki sürümler Apache License 2.0 ile, 1 Aralık 2026'dan sonra kısa bir süre yayımlanan kod ise önceki bildirimiyle FSL-1.1-ALv2 ile, ardından PolyForm Noncommercial License 1.0.0 ile kullanılabilir olmaya devam eder. Lisansın neye izin verdiğini [docs/LICENSING.md](docs/LICENSING.md) sade bir dille anlatır (İngilizce). Fleetify adı ve logosu bu lisansların kapsamında değildir: [TRADEMARKS.md](TRADEMARKS.md). Burada adı geçen Claude Code, Codex ve diğer ajan ve hizmetler, sahiplerinin ticari markalarıdır; Fleetify'ın bunlarla bir bağlantısı yoktur.
