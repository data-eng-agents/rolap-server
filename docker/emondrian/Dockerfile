FROM docker.arvancloud.ir/library/tomcat:9-jdk17

RUN rm -rf /usr/local/tomcat/webapps/*

ADD https://github.com/SergeiSemenkov/eMondrian/releases/latest/download/emondrian.war \
    /usr/local/tomcat/webapps/emondrian.war

# MySQL Connector/J (the WAR ships postgres/clickhouse/hsqldb drivers only)
ADD https://repo1.maven.org/maven2/com/mysql/mysql-connector-j/8.0.33/mysql-connector-j-8.0.33.jar \
    /opt/jdbc/mysql-connector-j.jar

COPY docker-entrypoint.sh /usr/local/bin/docker-entrypoint.sh
COPY xmla-healthcheck.sh xmla-discover-cubes.xml /usr/local/bin/
RUN chmod +x /usr/local/bin/docker-entrypoint.sh /usr/local/bin/xmla-healthcheck.sh

EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/docker-entrypoint.sh"]
CMD ["catalina.sh", "run"]
